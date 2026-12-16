//! A small Chrome DevTools Protocol client.
//!
//! A [`CdpChannel`] sends commands to one target (a page or the browser) and gets the answers
//! back. Where the commands go is up to the engine: a WebSocket on the local debugging port
//! for a Chromium browser, the native DevTools API for WebView2. Protocol events are only
//! delivered when the channel was opened with events, which Rustlook does for the session
//! watcher and for the discovery mode.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::error::BridgeError;

/// How long a page script may run by default.
pub const EVALUATE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a plain protocol command may take.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
/// An attachment arrives as one base64 frame.
const MAX_MESSAGE_BYTES: usize = 128 * 1024 * 1024;

/// A protocol event of the target, e.g. `Page.frameNavigated`.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    /// The child session (a worker of the page) the event comes from, when it is not the
    /// target of the channel itself.
    pub session_id: Option<String>,
}

impl CdpEvent {
    /// An event of the target of the channel.
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        CdpEvent {
            method: method.into(),
            params,
            session_id: None,
        }
    }
}

/// A command on its way to the target, for engines that serve commands themselves.
pub struct CdpCommand {
    pub method: String,
    pub params: Value,
    /// The child session the command is for. `None` is the target of the channel.
    pub session_id: Option<String>,
    reply: oneshot::Sender<Result<Value, BridgeError>>,
}

impl CdpCommand {
    pub fn respond(self, outcome: Result<Value, BridgeError>) {
        let _ = self.reply.send(outcome);
    }
}

/// The receiving end of the protocol events of a channel.
pub struct CdpEvents {
    receiver: mpsc::UnboundedReceiver<CdpEvent>,
}

impl CdpEvents {
    /// The next event, or `None` once the connection is gone.
    pub async fn recv(&mut self) -> Option<CdpEvent> {
        self.receiver.recv().await
    }
}

/// Both ends of a channel, for an engine that serves the commands itself.
pub struct CdpEndpoints {
    pub channel: CdpChannel,
    pub events: Option<CdpEvents>,
    pub commands: mpsc::UnboundedReceiver<CdpCommand>,
    pub event_sink: Option<mpsc::UnboundedSender<CdpEvent>>,
}

/// Sends protocol commands to one target. Cheap to clone; all clones share the connection.
#[derive(Clone)]
pub struct CdpChannel {
    commands: mpsc::UnboundedSender<CdpCommand>,
}

impl CdpChannel {
    /// A channel whose commands the caller serves from `commands`.
    pub fn endpoints(with_events: bool) -> CdpEndpoints {
        let (command_sender, commands) = mpsc::unbounded_channel();
        let (event_sink, events) = if with_events {
            let (sender, receiver) = mpsc::unbounded_channel();
            (Some(sender), Some(CdpEvents { receiver }))
        } else {
            (None, None)
        };
        CdpEndpoints {
            channel: CdpChannel {
                commands: command_sender,
            },
            events,
            commands,
            event_sink,
        }
    }

    /// Connects to a DevTools WebSocket such as `ws://127.0.0.1:<port>/devtools/page/<id>`.
    pub async fn connect(
        websocket_url: &str,
        with_events: bool,
    ) -> Result<(CdpChannel, Option<CdpEvents>), BridgeError> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let connecting = connect_async_with_config(websocket_url, Some(config), false);
        let (stream, _) = tokio::time::timeout(COMMAND_TIMEOUT, connecting)
            .await
            .map_err(|_| BridgeError::Timeout(COMMAND_TIMEOUT))?
            .map_err(|error| {
                BridgeError::protocol(format!("DevTools connection failed: {error}"))
            })?;
        let endpoints = CdpChannel::endpoints(with_events);
        tokio::spawn(pump(stream, endpoints.commands, endpoints.event_sink));
        Ok((endpoints.channel, endpoints.events))
    }

    /// Whether the connection behind the channel is gone.
    pub fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }

    /// Runs one protocol command and waits up to [`COMMAND_TIMEOUT`] for its result.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        self.call_within(method, params, COMMAND_TIMEOUT).await
    }

    pub async fn call_within(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BridgeError> {
        self.send_command(None, method, params, timeout).await
    }

    /// Runs a command in a child session of the target, such as a worker attached with
    /// `Target.setAutoAttach` in flat mode. Only the discovery mode needs this.
    pub async fn call_in_session(
        &self,
        session_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, BridgeError> {
        self.send_command(Some(session_id.to_owned()), method, params, COMMAND_TIMEOUT)
            .await
    }

    async fn send_command(
        &self,
        session_id: Option<String>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BridgeError> {
        let (reply, answer) = oneshot::channel();
        let command = CdpCommand {
            method: method.to_owned(),
            params,
            session_id,
            reply,
        };
        self.commands.send(command).map_err(|_| closed())?;
        tokio::time::timeout(timeout, answer)
            .await
            .map_err(|_| BridgeError::Timeout(timeout))?
            .map_err(|_| closed())?
    }

    /// Evaluates `expression` in the page, awaits a returned promise, and gives the value back
    /// as JSON. A thrown exception becomes a [`BridgeError::Protocol`].
    pub async fn evaluate(&self, expression: &str) -> Result<Value, BridgeError> {
        self.evaluate_within(expression, EVALUATE_TIMEOUT).await
    }

    pub async fn evaluate_within(
        &self,
        expression: &str,
        timeout: Duration,
    ) -> Result<Value, BridgeError> {
        let params = json!({
            "expression": expression,
            "awaitPromise": true,
            "returnByValue": true,
        });
        let result = self
            .call_within("Runtime.evaluate", params, timeout)
            .await?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details
                .pointer("/exception/description")
                .or_else(|| details.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            return Err(BridgeError::protocol(format!("page script failed: {text}")));
        }
        Ok(result
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Runs `source` in every future document of the target and once in the current one.
    pub async fn inject_script(&self, source: &str) -> Result<(), BridgeError> {
        self.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": source}),
        )
        .await?;
        self.evaluate(source).await.map(drop)
    }
}

fn closed() -> BridgeError {
    BridgeError::protocol("the DevTools connection is closed")
}

async fn events_closed(events: &Option<mpsc::UnboundedSender<CdpEvent>>) {
    match events {
        Some(sender) => sender.closed().await,
        None => std::future::pending().await,
    }
}

/// Moves commands and answers between the channel and the WebSocket until either side closes.
async fn pump<S>(
    mut stream: S,
    mut commands: mpsc::UnboundedReceiver<CdpCommand>,
    events: Option<mpsc::UnboundedSender<CdpEvent>>,
) where
    S: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Sink<Message>
        + Unpin,
{
    let mut pending: HashMap<u64, oneshot::Sender<Result<Value, BridgeError>>> = HashMap::new();
    let mut next_id: u64 = 1;
    let mut commands_open = true;
    loop {
        tokio::select! {
            command = commands.recv(), if commands_open => {
                let Some(command) = command else {
                    // Every sender is gone. Without an event listener nobody needs the socket.
                    if events.is_none() {
                        break;
                    }
                    commands_open = false;
                    continue;
                };
                let id = next_id;
                next_id += 1;
                let mut frame = json!({"id": id, "method": command.method, "params": command.params});
                if let Some(session_id) = &command.session_id {
                    frame["sessionId"] = json!(session_id);
                }
                if stream.send(Message::text(frame.to_string())).await.is_err() {
                    command.respond(Err(closed()));
                    break;
                }
                pending.insert(id, command.reply);
            }
            message = stream.next() => {
                let Some(Ok(message)) = message else { break };
                let text = match message {
                    Message::Text(text) => text,
                    Message::Close(_) => break,
                    _ => continue,
                };
                let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                if let Some(id) = frame.get("id").and_then(Value::as_u64) {
                    if let Some(reply) = pending.remove(&id) {
                        let _ = reply.send(answer_of(&frame));
                    }
                } else if let Some(events) = &events
                    && let Some(method) = frame.get("method").and_then(Value::as_str)
                {
                    let event = CdpEvent {
                        method: method.to_owned(),
                        params: frame.get("params").cloned().unwrap_or(Value::Null),
                        session_id: frame
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                    if events.send(event).is_err() {
                        break;
                    }
                }
            }
            _ = events_closed(&events) => break,
        }
    }
    for (_, reply) in pending {
        let _ = reply.send(Err(closed()));
    }
}

fn answer_of(frame: &Value) -> Result<Value, BridgeError> {
    if let Some(failure) = frame.get("error") {
        let reason = failure
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        return Err(BridgeError::protocol(reason));
    }
    Ok(frame.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A scripted DevTools server for tests.

    use super::*;

    /// Answers every command with what `answer(method, params)` gives: `Ok(result)`,
    /// or `Err(message)` for a protocol error. Returns the WebSocket URL.
    pub(crate) async fn serve(
        answer: impl Fn(&str, &Value) -> Result<Value, String> + Send + 'static,
    ) -> String {
        serve_with_events(answer, Vec::new()).await
    }

    /// Like [`serve`], and sends `events` right after the first command.
    pub(crate) async fn serve_with_events(
        answer: impl Fn(&str, &Value) -> Result<Value, String> + Send + 'static,
        events: Vec<CdpEvent>,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = tokio_tungstenite::accept_async(socket).await.unwrap();
            let mut events = Some(events);
            while let Some(Ok(Message::Text(text))) = stream.next().await {
                let frame: Value = serde_json::from_str(text.as_str()).unwrap();
                let method = frame["method"].as_str().unwrap_or_default();
                let mut reply = match answer(method, &frame["params"]) {
                    Ok(result) => json!({"id": frame["id"], "result": result}),
                    Err(message) => json!({"id": frame["id"], "error": {"message": message}}),
                };
                // As Chromium does in flat mode, the answer names the session it is for.
                if let Some(session_id) = frame.get("sessionId") {
                    reply["sessionId"] = session_id.clone();
                    reply["result"]["sessionSeen"] = session_id.clone();
                }
                if stream.send(Message::text(reply.to_string())).await.is_err() {
                    break;
                }
                for event in events.take().unwrap_or_default() {
                    let mut frame = json!({"method": event.method, "params": event.params});
                    if let Some(session_id) = &event.session_id {
                        frame["sessionId"] = json!(session_id);
                    }
                    let _ = stream.send(Message::text(frame.to_string())).await;
                }
            }
        });
        format!("ws://{address}")
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{serve, serve_with_events};
    use super::*;

    #[tokio::test]
    async fn a_command_gets_its_own_answer() {
        let url = serve(|method, params| Ok(json!({"echo": method, "params": params}))).await;
        let (channel, events) = CdpChannel::connect(&url, false).await.unwrap();
        assert!(events.is_none());
        let (first, second) = tokio::join!(
            channel.call("Page.enable", json!({"a": 1})),
            channel.call("Runtime.enable", json!({"b": 2})),
        );
        assert_eq!(
            first.unwrap(),
            json!({"echo": "Page.enable", "params": {"a": 1}})
        );
        assert_eq!(
            second.unwrap(),
            json!({"echo": "Runtime.enable", "params": {"b": 2}})
        );
    }

    #[tokio::test]
    async fn a_protocol_error_comes_back_as_an_error() {
        let url = serve(|_, _| Err("'Nope.nope' wasn't found".to_owned())).await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        let error = channel.call("Nope.nope", json!({})).await.unwrap_err();
        assert!(
            matches!(&error, BridgeError::Protocol(text) if text.contains("wasn't found")),
            "{error}"
        );
    }

    #[tokio::test]
    async fn evaluate_returns_the_value_of_the_page() {
        let url = serve(|method, params| {
            assert_eq!(method, "Runtime.evaluate");
            assert_eq!(params["awaitPromise"], true);
            assert_eq!(params["returnByValue"], true);
            Ok(json!({"result": {"type": "object", "value": {"answer": 42}}}))
        })
        .await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        assert_eq!(channel.evaluate("x").await.unwrap(), json!({"answer": 42}));
    }

    #[tokio::test]
    async fn a_thrown_exception_is_an_error_without_credentials() {
        let url = serve(|_, _| {
            Ok(json!({
                "result": {"type": "object"},
                "exceptionDetails": {
                    "text": "Uncaught",
                    "exception": {"description": "Error: 401 with Authorization: Bearer abc.def.ghi"}
                }
            }))
        })
        .await;
        let (channel, _) = CdpChannel::connect(&url, false).await.unwrap();
        let error = channel.evaluate("x").await.unwrap_err().to_string();
        assert!(error.contains("page script failed"), "{error}");
        assert!(!error.contains("abc.def.ghi"), "{error}");
    }

    #[tokio::test]
    async fn events_arrive_only_when_asked_for() {
        let navigated = CdpEvent::new(
            "Page.frameNavigated",
            json!({"frame": {"url": "https://outlook.office.com/mail/"}}),
        );
        let url = serve_with_events(|_, _| Ok(json!({})), vec![navigated.clone()]).await;
        let (channel, events) = CdpChannel::connect(&url, true).await.unwrap();
        channel.call("Page.enable", json!({})).await.unwrap();
        assert_eq!(events.unwrap().recv().await, Some(navigated));
    }

    #[tokio::test]
    async fn commands_and_events_of_a_worker_session_carry_its_id() {
        let from_worker = CdpEvent {
            session_id: Some("WORKER".into()),
            ..CdpEvent::new("Network.requestWillBeSent", json!({"requestId": "1"}))
        };
        let url = serve_with_events(|_, _| Ok(json!({})), vec![from_worker.clone()]).await;
        let (channel, events) = CdpChannel::connect(&url, true).await.unwrap();
        let answer = channel
            .call_in_session("WORKER", "Network.enable", json!({}))
            .await
            .unwrap();
        assert_eq!(answer["sessionSeen"], "WORKER");
        let mut events = events.unwrap();
        assert_eq!(events.recv().await, Some(from_worker));
        let plain = channel.call("Network.enable", json!({})).await.unwrap();
        assert_eq!(plain.get("sessionSeen"), None);
    }

    #[tokio::test]
    async fn a_closed_connection_fails_the_pending_and_later_commands() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = tokio_tungstenite::accept_async(socket).await.unwrap();
            // Read one command, then drop the connection without answering.
            let _ = stream.next().await;
        });
        let (channel, _) = CdpChannel::connect(&format!("ws://{address}"), false)
            .await
            .unwrap();
        let error = channel.call("Page.enable", json!({})).await.unwrap_err();
        assert!(matches!(error, BridgeError::Protocol(_)), "{error}");
        let error = channel.call("Page.enable", json!({})).await.unwrap_err();
        assert!(matches!(error, BridgeError::Protocol(_)), "{error}");
        assert!(channel.is_closed());
    }

    #[tokio::test]
    async fn a_command_without_answer_times_out() {
        let endpoints = CdpChannel::endpoints(false);
        let _keep_commands_unanswered = endpoints.commands;
        let error = endpoints
            .channel
            .call_within("Page.enable", json!({}), Duration::from_millis(20))
            .await
            .unwrap_err();
        assert!(matches!(error, BridgeError::Timeout(_)), "{error}");
    }

    #[tokio::test]
    async fn an_engine_can_serve_the_commands_itself() {
        let mut endpoints = CdpChannel::endpoints(false);
        tokio::spawn(async move {
            while let Some(command) = endpoints.commands.recv().await {
                let method = command.method.clone();
                command.respond(Ok(json!({"served": method})));
            }
        });
        let answer = endpoints
            .channel
            .call("Page.reload", json!({}))
            .await
            .unwrap();
        assert_eq!(answer, json!({"served": "Page.reload"}));
    }

    #[tokio::test]
    async fn connecting_to_nothing_is_an_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let outcome = CdpChannel::connect(&format!("ws://{address}"), false).await;
        assert!(outcome.is_err());
    }
}

//! The [`Bridge`] trait: everything above this crate talks to Outlook Web through it, and the
//! tests replace it with [`MockBridge`].

use std::sync::Mutex;

use serde::de::DeserializeOwned;

use crate::engine::BoxFuture;
use crate::error::BridgeError;
use crate::request::{Request, Response};
use crate::session::SessionState;

/// Sends API calls to Outlook Web and knows the state of the session.
pub trait Bridge: Send + Sync {
    /// Runs `request` in the page, with the queue's limits and retries.
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, BridgeError>>;

    fn session_state(&self) -> SessionState;
}

/// Typed calls on any [`Bridge`].
pub trait BridgeExt: Bridge {
    /// Sends `request` and decodes the JSON answer as `T`.
    fn call<T: DeserializeOwned>(
        &self,
        request: Request,
    ) -> impl Future<Output = Result<T, BridgeError>> + Send {
        async move { self.send(request).await?.json() }
    }
}

impl<B: Bridge + ?Sized> BridgeExt for B {}

type Handler = dyn Fn(&Request) -> Result<Response, BridgeError> + Send + Sync;

/// A bridge without a browser: answers come from a closure and every request is recorded.
pub struct MockBridge {
    handler: Box<Handler>,
    requests: Mutex<Vec<Request>>,
    state: Mutex<SessionState>,
}

impl MockBridge {
    pub fn new(
        handler: impl Fn(&Request) -> Result<Response, BridgeError> + Send + Sync + 'static,
    ) -> Self {
        MockBridge {
            handler: Box::new(handler),
            requests: Mutex::new(Vec::new()),
            state: Mutex::new(SessionState::SignedIn),
        }
    }

    /// Answers every request with `200` and `body`.
    pub fn answering(body: serde_json::Value) -> Self {
        MockBridge::new(move |_| Ok(Response::ok(body.clone())))
    }

    pub fn set_session_state(&self, state: SessionState) {
        *self.state.lock().expect("mock state") = state;
    }

    /// Every request sent so far, oldest first.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("mock requests").clone()
    }
}

impl Bridge for MockBridge {
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, BridgeError>> {
        Box::pin(async move {
            request.check_url()?;
            if !self.session_state().is_usable() {
                return Err(BridgeError::SignInRequired);
            }
            let outcome = (self.handler)(&request);
            self.requests.lock().expect("mock requests").push(request);
            outcome
        })
    }

    fn session_state(&self) -> SessionState {
        *self.state.lock().expect("mock state")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Folder {
        name: String,
    }

    #[tokio::test]
    async fn a_typed_call_decodes_the_answer_and_is_recorded() {
        let bridge = MockBridge::answering(json!({"name": "Inbox"}));
        let folder: Folder = bridge.call(Request::get("/folders/inbox")).await.unwrap();
        assert_eq!(
            folder,
            Folder {
                name: "Inbox".into()
            }
        );
        assert_eq!(bridge.requests().len(), 1);
        assert_eq!(bridge.requests()[0].url, "/folders/inbox");
    }

    #[tokio::test]
    async fn the_trait_object_is_usable() {
        let bridge: Box<dyn Bridge> = Box::new(MockBridge::answering(json!({"name": "Sent"})));
        let folder: Folder = bridge.call(Request::get("/folders/sent")).await.unwrap();
        assert_eq!(folder.name, "Sent");
    }

    #[tokio::test]
    async fn without_a_session_nothing_is_sent() {
        let bridge = MockBridge::answering(json!({}));
        bridge.set_session_state(SessionState::Expired);
        let error = bridge.send(Request::get("/x")).await.unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");
        assert!(bridge.requests().is_empty());
    }

    #[tokio::test]
    async fn the_mock_refuses_urls_outside_outlook_web_too() {
        let bridge = MockBridge::answering(json!({}));
        assert!(
            bridge
                .send(Request::get("https://evil.example/"))
                .await
                .is_err()
        );
    }
}

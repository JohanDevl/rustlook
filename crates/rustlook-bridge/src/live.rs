//! The real bridge: an [`Engine`], the page it holds, the call queue and the session state.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, watch};

use crate::bridge::Bridge;
use crate::cdp::CdpEvents;
use crate::engine::{BoxFuture, Engine};
use crate::error::BridgeError;
use crate::page::{Fetch, Page, PageSnapshot};
use crate::queue::{Queue, RetryPolicy};
use crate::request::{Request, Response};
use crate::session::{PageLocation, SessionState};

/// How often the page is looked at while the user signs in.
const SIGN_IN_POLL: Duration = Duration::from_millis(500);
/// How long the page gets after the engine started to show where it stands.
const FIRST_PAGE_WAIT: Duration = Duration::from_secs(30);

/// Checks, with a real call, that Outlook Web answers for the signed-in user.
pub type Probe = Arc<dyn for<'a> Fn(&'a dyn Fetch) -> BoxFuture<'a, bool> + Send + Sync>;

#[derive(Clone)]
pub struct LiveOptions {
    /// Requests running in the page at once.
    pub concurrency: usize,
    pub retry: RetryPolicy,
    /// Whether a session is expected in the profile. Then the window is hidden from the start
    /// and a sign-in page means the session expired.
    pub expect_session: bool,
    /// An extra check, with a real call, that the page is signed in. Without one, the page
    /// counts as signed in once it has made an authenticated call of its own.
    pub probe: Option<Probe>,
    /// The page the engine is sent to: Outlook Web.
    pub home_url: String,
}

impl Default for LiveOptions {
    fn default() -> Self {
        LiveOptions {
            concurrency: 4,
            retry: RetryPolicy::default(),
            expect_session: false,
            probe: None,
            home_url: crate::OWA_START_URL.to_owned(),
        }
    }
}

/// The page of the engine, attached again whenever its connection is lost.
pub struct PageSlot {
    engine: Arc<dyn Engine>,
    page: Mutex<Option<Page>>,
}

impl PageSlot {
    fn new(engine: Arc<dyn Engine>) -> Self {
        PageSlot {
            engine,
            page: Mutex::new(None),
        }
    }

    /// The attached page. Starts the engine or reconnects when needed.
    pub async fn page(&self) -> Result<Page, BridgeError> {
        let mut slot = self.page.lock().await;
        if let Some(page) = slot.as_ref().filter(|page| !page.channel().is_closed()) {
            return Ok(page.clone());
        }
        let (channel, _) = self.engine.open_page(false).await?;
        let page = Page::attach(channel).await?;
        *slot = Some(page.clone());
        Ok(page)
    }

    async fn forget(&self) {
        *self.page.lock().await = None;
    }
}

impl Fetch for PageSlot {
    fn fetch<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, Result<Response, BridgeError>> {
        Box::pin(async move { self.page().await?.fetch(request).await })
    }
}

/// A URL without its query and fragment, which is all a log needs of it.
fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or_default()
}

/// The bridge to a real Outlook Web page.
pub struct LiveBridge {
    engine: Arc<dyn Engine>,
    queue: Queue<PageSlot>,
    state: watch::Sender<SessionState>,
    options: LiveOptions,
}

impl LiveBridge {
    pub fn new(engine: Arc<dyn Engine>, options: LiveOptions) -> Self {
        let slot = PageSlot::new(engine.clone());
        LiveBridge {
            queue: Queue::new(slot, options.concurrency, options.retry.clone()),
            engine,
            state: watch::channel(SessionState::default()).0,
            options,
        }
    }

    pub fn engine(&self) -> &Arc<dyn Engine> {
        &self.engine
    }

    /// The session state, for a UI that follows it.
    pub fn watch_session(&self) -> watch::Receiver<SessionState> {
        self.state.subscribe()
    }

    fn set_state(&self, state: SessionState) {
        self.state.send_if_modified(|current| {
            let changed = *current != state;
            if changed {
                tracing::info!(from = ?*current, to = ?state, "session state");
                *current = state;
            }
            changed
        });
    }

    /// A second channel to the page that also delivers its protocol events (discovery mode).
    pub async fn open_events(&self) -> Result<(Page, CdpEvents), BridgeError> {
        let (channel, events) = self.engine.open_page(true).await?;
        let events = events.ok_or_else(|| BridgeError::protocol("the engine gave no events"))?;
        Ok((Page::attach(channel).await?, events))
    }

    /// Starts the engine and works out the session state. With an expected session the window
    /// is hidden right away; it comes back if a sign-in turns out to be needed.
    pub async fn start(&self) -> Result<SessionState, BridgeError> {
        if self.options.expect_session {
            self.engine.start_hidden().await?;
        } else {
            self.engine.start().await?;
        }
        self.go_home().await?;
        let deadline = tokio::time::Instant::now() + FIRST_PAGE_WAIT;
        loop {
            let (state, location) = self.observe().await?;
            let settled = state == SessionState::SignedIn || location == PageLocation::SignIn;
            if settled || tokio::time::Instant::now() >= deadline {
                return Ok(state);
            }
            tokio::time::sleep(SIGN_IN_POLL).await;
        }
    }

    /// Takes the page of the engine as it is now, and sends it to Outlook Web when it is on
    /// the start page. The engine starts on a blank page, so that the script is in place
    /// before Outlook Web runs: it has to see the page's first calls.
    async fn go_home(&self) -> Result<(), BridgeError> {
        let page = self.queue.fetcher().page().await?;
        if page.snapshot().await?.location() == PageLocation::Other {
            page.navigate(&self.options.home_url).await?;
        }
        Ok(())
    }

    /// After the engine showed or hid its window: it may have started again, with a new page.
    async fn after_switch(&self) -> Result<(), BridgeError> {
        self.queue.fetcher().forget().await;
        self.go_home().await
    }

    /// Looks at the page and updates the session state.
    pub async fn refresh(&self) -> Result<SessionState, BridgeError> {
        Ok(self.observe().await?.0)
    }

    async fn observe(&self) -> Result<(SessionState, PageLocation), BridgeError> {
        let snapshot = match self.snapshot().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                // The page or the engine went away: the next call attaches again.
                self.queue.fetcher().forget().await;
                return Err(error);
            }
        };
        let location = snapshot.location();
        tracing::debug!(page = %without_query(&snapshot.url), ?location, "page");
        let previous = *self.state.borrow();
        let state = match location {
            PageLocation::Owa => {
                // Outlook Web loads first and sends a visitor without session to the sign-in
                // a second later. Only a page that made an authenticated call has a session.
                let mut answers = self.page_session_ready().await?;
                if answers && let Some(probe) = &self.options.probe {
                    answers = probe(self.queue.fetcher()).await;
                }
                if answers {
                    SessionState::SignedIn
                } else {
                    // Still loading, or about to leave for the sign-in page.
                    previous
                }
            }
            PageLocation::SignIn => match previous {
                SessionState::SigningIn => SessionState::SigningIn,
                SessionState::SignedIn | SessionState::Expired => SessionState::Expired,
                SessionState::SignedOut if self.options.expect_session => SessionState::Expired,
                SessionState::SignedOut => SessionState::SignedOut,
            },
            PageLocation::Other => previous,
        };
        self.set_state(state);
        Ok((state, location))
    }

    async fn snapshot(&self) -> Result<PageSnapshot, BridgeError> {
        self.queue.fetcher().page().await?.snapshot().await
    }

    async fn page_session_ready(&self) -> Result<bool, BridgeError> {
        Ok(self.queue.fetcher().page().await?.session().await?.ready)
    }

    /// Shows the window and waits until the user has signed in, then hides it again.
    /// Returns at once when the session is already there. Closing the window gives up: the
    /// answer is [`BridgeError::SignInRequired`], and the sign-in can be asked for again.
    pub async fn sign_in(&self, timeout: Duration) -> Result<(), BridgeError> {
        if self.refresh().await? == SessionState::SignedIn {
            return Ok(());
        }
        self.set_state(SessionState::SigningIn);
        self.engine.show().await?;
        self.after_switch().await?;
        let deadline = tokio::time::Instant::now() + timeout;
        // An engine may take a moment to bring its window up.
        let mut shown = false;
        loop {
            // Before the page is looked at: looking at it would open a new, blank window.
            let still_shown = self.engine.is_shown().await;
            if shown && !still_shown {
                return self.sign_in_abandoned().await;
            }
            shown = still_shown;
            match self.refresh().await {
                Ok(SessionState::SignedIn) => break,
                Ok(_) => {}
                // The page is between two documents.
                Err(error) => tracing::debug!(%error, "the page did not answer during the sign-in"),
            }
            if tokio::time::Instant::now() >= deadline {
                self.set_state(SessionState::SignedOut);
                return Err(BridgeError::Timeout(timeout));
            }
            tokio::time::sleep(SIGN_IN_POLL).await;
        }
        match self.engine.hide().await {
            Ok(()) => {
                self.after_switch().await?;
                // The page that answers now may be a new one: wait until Outlook Web made
                // its first authenticated call there, so that Rustlook's calls have a
                // session to borrow.
                let deadline = tokio::time::Instant::now() + FIRST_PAGE_WAIT;
                while !self.page_session_ready().await.unwrap_or(false)
                    && tokio::time::Instant::now() < deadline
                {
                    tokio::time::sleep(SIGN_IN_POLL).await;
                }
            }
            Err(error) => tracing::debug!(%error, "could not hide the window"),
        }
        Ok(())
    }

    /// The user closed the window before the end of the sign-in. The engine goes back to
    /// running without a window, ready for the next attempt.
    async fn sign_in_abandoned(&self) -> Result<(), BridgeError> {
        tracing::info!("the sign-in window was closed before the end");
        self.queue.fetcher().forget().await;
        self.set_state(SessionState::SignedOut);
        self.engine.hide().await?;
        Err(BridgeError::SignInRequired)
    }

    /// Stops the engine. The session stays in the browser profile for the next start.
    pub async fn shutdown(&self) -> Result<(), BridgeError> {
        self.queue.fetcher().forget().await;
        self.engine.stop().await
    }

    /// Stops the engine and deletes the session: the next sign-in starts from nothing, with
    /// any account. No call goes out until then.
    pub async fn forget_session(&self) -> Result<(), BridgeError> {
        self.set_state(SessionState::SignedOut);
        self.queue.fetcher().forget().await;
        self.engine.forget().await
    }
}

impl Bridge for LiveBridge {
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, BridgeError>> {
        Box::pin(async move {
            // Calls only go out from a page that is on Outlook Web with a session.
            if !self.session_state().is_usable() {
                return Err(BridgeError::SignInRequired);
            }
            let outcome = self.queue.send(&request).await;
            if matches!(outcome, Err(BridgeError::SignInRequired)) {
                self.set_state(SessionState::Expired);
            }
            outcome
        })
    }

    fn session_state(&self) -> SessionState {
        *self.state.borrow()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use serde_json::{Value, json};

    use super::*;
    use crate::cdp::CdpChannel;
    use crate::engine::OpenedPage;

    /// An engine whose page is served by the test: it answers `location.href` with `url` and
    /// script calls with `answer`.
    struct FakeEngine {
        /// Whether the page made an authenticated call of its own.
        session: Arc<AtomicBool>,
        navigated_to: Arc<std::sync::Mutex<Vec<String>>>,
        url: Arc<std::sync::Mutex<String>>,
        status: Arc<AtomicUsize>,
        shown: AtomicBool,
        /// Whether the user closed the window.
        closed: AtomicBool,
        hidden: AtomicBool,
        stopped: AtomicBool,
        opened: AtomicUsize,
    }

    impl FakeEngine {
        fn at(url: &str) -> Arc<Self> {
            Arc::new(FakeEngine {
                session: Arc::new(AtomicBool::new(true)),
                navigated_to: Arc::default(),
                url: Arc::new(std::sync::Mutex::new(url.to_owned())),
                status: Arc::new(AtomicUsize::new(200)),
                shown: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                hidden: AtomicBool::new(false),
                stopped: AtomicBool::new(false),
                opened: AtomicUsize::new(0),
            })
        }

        fn navigate(&self, url: &str) {
            *self.url.lock().unwrap() = url.to_owned();
        }
    }

    impl Engine for FakeEngine {
        fn start(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
            Box::pin(async { Ok(()) })
        }

        fn open_page(&self, _: bool) -> BoxFuture<'_, Result<OpenedPage, BridgeError>> {
            Box::pin(async move {
                self.opened.fetch_add(1, Ordering::SeqCst);
                let mut endpoints = CdpChannel::endpoints(false);
                let url = self.url.clone();
                let session = self.session.clone();
                let navigated_to = self.navigated_to.clone();
                let status = self.status.clone();
                tokio::spawn(async move {
                    while let Some(command) = endpoints.commands.recv().await {
                        if command.method == "Page.navigate" {
                            let target = command.params["url"].as_str().unwrap_or_default();
                            navigated_to.lock().unwrap().push(target.to_owned());
                            *url.lock().unwrap() = target.to_owned();
                            command.respond(Ok(json!({})));
                            continue;
                        }
                        let expression = command.params["expression"].as_str().unwrap_or_default();
                        let value = if expression == crate::page::SNAPSHOT_EXPRESSION {
                            json!({"url": url.lock().unwrap().clone(), "loaded": true, "ageMs": 60_000})
                        } else if expression == crate::page::SESSION_EXPRESSION {
                            json!({"ready": session.load(Ordering::SeqCst), "ageMs": 10, "early": true})
                        } else if expression.starts_with("window.__rustlook.call(") {
                            json!({"status": status.load(Ordering::SeqCst), "headers": {}, "json": {"ok": true}})
                        } else {
                            Value::Null
                        };
                        command.respond(Ok(json!({"result": {"value": value}})));
                    }
                });
                Ok((endpoints.channel, None))
            })
        }

        fn show(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
            self.shown.store(true, Ordering::SeqCst);
            self.closed.store(false, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }

        fn hide(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
            self.hidden.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }

        fn is_shown(&self) -> BoxFuture<'_, bool> {
            Box::pin(async {
                self.shown.load(Ordering::SeqCst) && !self.closed.load(Ordering::SeqCst)
            })
        }

        fn is_running(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { true })
        }

        fn stop(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
            self.stopped.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }

        fn forget(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
            self.navigate("about:blank");
            self.stop()
        }
    }

    const OWA: &str = "https://outlook.office.com/mail/";
    const LOGIN: &str = "https://login.microsoftonline.com/common/oauth2/authorize";

    fn bridge(engine: &Arc<FakeEngine>, options: LiveOptions) -> LiveBridge {
        LiveBridge::new(engine.clone(), options)
    }

    fn bridge_for(engine: &Arc<FakeEngine>) -> LiveBridge {
        bridge(engine, LiveOptions::default())
    }

    #[tokio::test]
    async fn outlook_web_in_the_page_means_signed_in() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        assert_eq!(bridge.start().await.unwrap(), SessionState::SignedIn);
        assert_eq!(bridge.session_state(), SessionState::SignedIn);
        assert!(
            !engine.hidden.load(Ordering::SeqCst),
            "a first run stays visible"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn outlook_web_without_a_call_of_its_own_is_not_trusted_yet() {
        // Outlook Web loads first and redirects a visitor without session a second later.
        let engine = FakeEngine::at(OWA);
        engine.session.store(false, Ordering::SeqCst);
        let bridge = Arc::new(bridge(&engine, LiveOptions::default()));
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::SignedOut);
        let starting = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.start().await })
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
        engine.navigate(LOGIN);
        assert_eq!(starting.await.unwrap().unwrap(), SessionState::SignedOut);
    }

    #[tokio::test]
    async fn a_reload_does_not_end_the_session() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        assert_eq!(bridge.start().await.unwrap(), SessionState::SignedIn);
        // The new document has not made its first call yet.
        engine.session.store(false, Ordering::SeqCst);
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::SignedIn);
    }

    #[tokio::test]
    async fn a_blank_engine_is_sent_to_outlook_web_once_the_script_is_in_place() {
        let engine = FakeEngine::at("about:blank");
        let bridge = bridge(&engine, LiveOptions::default());
        assert_eq!(bridge.start().await.unwrap(), SessionState::SignedIn);
        assert_eq!(*engine.navigated_to.lock().unwrap(), [OWA]);

        // A page that is already somewhere is left where it is.
        let engine = FakeEngine::at(LOGIN);
        let bridge = bridge_for(&engine);
        bridge.start().await.unwrap();
        assert!(engine.navigated_to.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_sign_in_page_on_a_first_run_means_signed_out() {
        let engine = FakeEngine::at(LOGIN);
        let bridge = bridge(&engine, LiveOptions::default());
        assert_eq!(bridge.start().await.unwrap(), SessionState::SignedOut);
    }

    #[tokio::test]
    async fn a_sign_in_page_when_a_session_was_expected_means_expired() {
        let engine = FakeEngine::at(LOGIN);
        let options = LiveOptions {
            expect_session: true,
            ..LiveOptions::default()
        };
        let bridge = bridge(&engine, options);
        assert_eq!(bridge.start().await.unwrap(), SessionState::Expired);
        assert!(
            engine.hidden.load(Ordering::SeqCst),
            "hidden from the start"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_sign_in_shows_the_window_waits_and_hides_it_again() {
        let engine = FakeEngine::at(LOGIN);
        let bridge = Arc::new(bridge(&engine, LiveOptions::default()));
        bridge.start().await.unwrap();
        let mut states = bridge.watch_session();
        let signing_in = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.sign_in(Duration::from_secs(60)).await })
        };
        states
            .wait_for(|state| *state == SessionState::SigningIn)
            .await
            .unwrap();
        assert!(engine.shown.load(Ordering::SeqCst));
        assert!(!engine.hidden.load(Ordering::SeqCst));
        engine.navigate(OWA);
        signing_in.await.unwrap().unwrap();
        assert_eq!(bridge.session_state(), SessionState::SignedIn);
        assert!(engine.hidden.load(Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn the_sign_in_can_be_the_first_thing_asked() {
        let engine = FakeEngine::at("about:blank");
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.sign_in(Duration::from_secs(60)).await.unwrap();
        assert!(engine.shown.load(Ordering::SeqCst));
        assert_eq!(*engine.navigated_to.lock().unwrap(), [OWA]);
        assert_eq!(bridge.session_state(), SessionState::SignedIn);
    }

    #[tokio::test(start_paused = true)]
    async fn a_sign_in_nobody_finishes_times_out_as_signed_out() {
        let engine = FakeEngine::at(LOGIN);
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.start().await.unwrap();
        let error = bridge.sign_in(Duration::from_secs(5)).await.unwrap_err();
        assert!(matches!(error, BridgeError::Timeout(_)), "{error}");
        assert_eq!(bridge.session_state(), SessionState::SignedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_the_window_ends_the_sign_in_and_it_can_be_asked_for_again() {
        let engine = FakeEngine::at(LOGIN);
        let bridge = Arc::new(bridge(&engine, LiveOptions::default()));
        bridge.start().await.unwrap();
        let sign_in = || {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.sign_in(Duration::from_secs(600)).await })
        };
        let first = sign_in();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let opened = engine.opened.load(Ordering::SeqCst);
        engine.closed.store(true, Ordering::SeqCst);
        let error = first.await.unwrap().unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");
        assert_eq!(bridge.session_state(), SessionState::SignedOut);
        assert_eq!(
            engine.opened.load(Ordering::SeqCst),
            opened,
            "no blank window takes its place"
        );

        // Asked for again, the window is on the sign-in, not on a blank page.
        engine.navigate("about:blank");
        let second = sign_in();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(*engine.navigated_to.lock().unwrap(), [OWA]);
        second.await.unwrap().unwrap();
        assert_eq!(bridge.session_state(), SessionState::SignedIn);
    }

    #[tokio::test]
    async fn a_session_that_expires_is_noticed_on_refresh_and_on_a_call() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.start().await.unwrap();
        engine.navigate(LOGIN);
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::Expired);
        let error = bridge.send(Request::get("/owa/x")).await.unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");

        engine.navigate(OWA);
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::SignedIn);
        engine.status.store(440, Ordering::SeqCst);
        let error = bridge.send(Request::get("/owa/x")).await.unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");
        assert_eq!(bridge.session_state(), SessionState::Expired);
    }

    #[tokio::test]
    async fn a_failing_probe_keeps_the_page_from_counting_as_signed_in() {
        let engine = FakeEngine::at(OWA);
        let answers = Arc::new(AtomicBool::new(false));
        let probe_answers = answers.clone();
        let probe: Probe = Arc::new(move |_| {
            let answers = probe_answers.clone();
            Box::pin(async move { answers.load(Ordering::SeqCst) })
        });
        let options = LiveOptions {
            probe: Some(probe),
            ..LiveOptions::default()
        };
        let bridge = bridge(&engine, options);
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::SignedOut);
        answers.store(true, Ordering::SeqCst);
        assert_eq!(bridge.refresh().await.unwrap(), SessionState::SignedIn);
    }

    #[tokio::test]
    async fn calls_go_through_the_page_and_the_page_is_attached_once() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.start().await.unwrap();
        for _ in 0..3 {
            let response = bridge.send(Request::get("/owa/x")).await.unwrap();
            assert_eq!(response.body, json!({"ok": true}));
        }
        assert_eq!(engine.opened.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn shutdown_stops_the_engine() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.start().await.unwrap();
        bridge.shutdown().await.unwrap();
        assert!(engine.stopped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_session_that_was_forgotten_answers_no_call() {
        let engine = FakeEngine::at(OWA);
        let bridge = bridge(&engine, LiveOptions::default());
        bridge.start().await.unwrap();
        bridge.forget_session().await.unwrap();
        assert!(engine.stopped.load(Ordering::SeqCst));
        assert_eq!(bridge.session_state(), SessionState::SignedOut);
        let error = bridge.send(Request::get("/owa/x")).await.unwrap_err();
        assert!(matches!(error, BridgeError::SignInRequired), "{error}");
    }
}

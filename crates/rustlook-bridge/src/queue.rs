//! The call queue: bounded concurrency, retries with exponential backoff, and respect for
//! `Retry-After` when Outlook Web throttles (429) or is briefly unavailable (503).

use std::time::Duration;

use serde_json::Value;
use tokio::sync::Semaphore;

use crate::error::BridgeError;
use crate::page::Fetch;
use crate::request::{Request, Response};

/// How hard the queue tries before it gives up on a call.
#[derive(Debug, Clone, PartialEq)]
pub struct RetryPolicy {
    /// Attempts in total, the first one included.
    pub max_attempts: u32,
    /// The wait before the second attempt; doubled for each later one.
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// A `Retry-After` longer than this fails the call instead of holding it.
    pub max_retry_after: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(30),
            max_retry_after: Duration::from_secs(120),
        }
    }
}

impl RetryPolicy {
    /// The backoff before attempt `attempt + 1`, without jitter.
    fn backoff(&self, attempt: u32) -> Duration {
        let factor = 2u32.saturating_pow(attempt.saturating_sub(1));
        self.base_delay.saturating_mul(factor).min(self.max_delay)
    }
}

/// Up to a quarter of `delay` on top, so that calls that failed together do not retry together.
fn jitter(delay: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    delay.mul_f64(f64::from(nanos % 1000) / 4000.0)
}

enum Verdict {
    Done(Response),
    Fail(BridgeError),
    Retry {
        error: BridgeError,
        /// The wait the server asked for.
        after: Option<Duration>,
    },
}

/// The status Outlook Web answers when the session timed out.
const LOGIN_TIMEOUT: u16 = 440;
const MESSAGE_LIMIT: usize = 300;

fn error_message(response: &Response) -> String {
    if let Some(reason) = response.headers.get("x-owa-error") {
        return reason.clone();
    }
    let text = match &response.body {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    text.chars().take(MESSAGE_LIMIT).collect()
}

fn judge(outcome: Result<Response, BridgeError>, idempotent: bool) -> Verdict {
    let retry_if_safe = |error: BridgeError| {
        if idempotent {
            Verdict::Retry { error, after: None }
        } else {
            Verdict::Fail(error)
        }
    };
    match outcome {
        Ok(response) if response.is_success() => Verdict::Done(response),
        Ok(response) => {
            let after = response.retry_after();
            let error = BridgeError::http(response.status, error_message(&response), after);
            match response.status {
                401 | LOGIN_TIMEOUT => Verdict::Fail(BridgeError::SignInRequired),
                // The server did not process the call: safe to send again, even a write.
                429 | 503 => Verdict::Retry { error, after },
                408 | 500 | 502 | 504 => retry_if_safe(error),
                _ => Verdict::Fail(error),
            }
        }
        Err(error @ (BridgeError::Timeout(_) | BridgeError::Network(_))) => retry_if_safe(error),
        Err(error) => Verdict::Fail(error),
    }
}

/// Sends requests through a [`Fetch`], a few at a time, and retries what is worth retrying.
pub struct Queue<F> {
    fetcher: F,
    permits: Semaphore,
    policy: RetryPolicy,
}

impl<F: Fetch> Queue<F> {
    /// At most `concurrency` requests run in the page at once.
    pub fn new(fetcher: F, concurrency: usize, policy: RetryPolicy) -> Self {
        Queue {
            fetcher,
            permits: Semaphore::new(concurrency.max(1)),
            policy,
        }
    }

    pub fn fetcher(&self) -> &F {
        &self.fetcher
    }

    pub async fn send(&self, request: &Request) -> Result<Response, BridgeError> {
        request.check_url()?;
        let mut attempt = 1;
        loop {
            let outcome = {
                let _permit = self
                    .permits
                    .acquire()
                    .await
                    .map_err(|_| BridgeError::protocol("the call queue is closed"))?;
                self.fetcher.fetch(request).await
            };
            let (error, after) = match judge(outcome, request.idempotent) {
                Verdict::Done(response) => return Ok(response),
                Verdict::Fail(error) => return Err(error),
                Verdict::Retry { error, after } => (error, after),
            };
            let too_long = after.is_some_and(|after| after > self.policy.max_retry_after);
            if attempt >= self.policy.max_attempts || too_long {
                return Err(error);
            }
            let backoff = self.policy.backoff(attempt);
            let delay = after.unwrap_or(backoff).max(backoff);
            let delay = delay + jitter(backoff);
            tracing::debug!(call = %request.label, attempt, ?delay, %error, "retrying");
            tokio::time::sleep(delay).await;
            attempt += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;
    use tokio::time::Instant;

    use super::*;
    use crate::engine::BoxFuture;

    /// Answers with the scripted outcomes, in order, then with 200.
    #[derive(Default)]
    struct Scripted {
        outcomes: Mutex<VecDeque<Result<Response, BridgeError>>>,
        calls: AtomicUsize,
        running: AtomicUsize,
        most_running: AtomicUsize,
        hold: Duration,
    }

    impl Scripted {
        fn answering(outcomes: Vec<Result<Response, BridgeError>>) -> Self {
            Scripted {
                outcomes: Mutex::new(outcomes.into()),
                ..Scripted::default()
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Fetch for Scripted {
        fn fetch<'a>(&'a self, _: &'a Request) -> BoxFuture<'a, Result<Response, BridgeError>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
                self.most_running.fetch_max(running, Ordering::SeqCst);
                tokio::time::sleep(self.hold).await;
                self.running.fetch_sub(1, Ordering::SeqCst);
                let next = self.outcomes.lock().unwrap().pop_front();
                next.unwrap_or_else(|| Ok(Response::ok(json!({"done": true}))))
            })
        }
    }

    fn status(status: u16) -> Result<Response, BridgeError> {
        Ok(Response {
            status,
            ..Response::default()
        })
    }

    fn throttled(seconds: u64) -> Result<Response, BridgeError> {
        let mut response = Response {
            status: 429,
            ..Response::default()
        };
        response
            .headers
            .insert("retry-after".into(), seconds.to_string());
        Ok(response)
    }

    fn queue(outcomes: Vec<Result<Response, BridgeError>>) -> Queue<Scripted> {
        Queue::new(Scripted::answering(outcomes), 4, RetryPolicy::default())
    }

    fn read() -> Request {
        Request::get("/owa/service.svc?action=FindItem")
    }

    fn write() -> Request {
        Request::post("/owa/service.svc?action=CreateItem", json!({}))
    }

    #[tokio::test(start_paused = true)]
    async fn a_success_goes_through_at_once() {
        let queue = queue(vec![]);
        let response = queue.send(&read()).await.unwrap();
        assert_eq!(response.body, json!({"done": true}));
        assert_eq!(queue.fetcher().calls(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn throttling_waits_for_retry_after_then_succeeds() {
        let queue = queue(vec![throttled(7)]);
        let started = Instant::now();
        queue.send(&read()).await.unwrap();
        let waited = started.elapsed();
        assert!(waited >= Duration::from_secs(7), "{waited:?}");
        assert!(waited < Duration::from_secs(8), "{waited:?}");
        assert_eq!(queue.fetcher().calls(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_throttled_write_is_retried_because_the_server_did_not_process_it() {
        let queue = queue(vec![throttled(1), status(503)]);
        queue.send(&write()).await.unwrap();
        assert_eq!(queue.fetcher().calls(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_after_that_is_too_long_fails_with_the_wait() {
        let queue = queue(vec![throttled(3600)]);
        let error = queue.send(&read()).await.unwrap_err();
        assert!(
            matches!(error, BridgeError::Http { status: 429, retry_after: Some(wait), .. } if wait == Duration::from_secs(3600)),
            "{error}"
        );
        assert_eq!(queue.fetcher().calls(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn server_errors_back_off_exponentially_and_give_up() {
        let queue = queue(vec![status(500), status(502), status(504), status(500)]);
        let started = Instant::now();
        let error = queue.send(&read()).await.unwrap_err();
        assert!(
            matches!(error, BridgeError::Http { status: 500, .. }),
            "{error}"
        );
        assert_eq!(queue.fetcher().calls(), 4);
        // 0.5 s + 1 s + 2 s, each with up to a quarter of jitter.
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(3500), "{waited:?}");
        assert!(waited <= Duration::from_millis(4400), "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_survives_timeouts_and_network_errors() {
        let queue = queue(vec![
            Err(BridgeError::Timeout(Duration::from_secs(30))),
            Err(BridgeError::Network("Failed to fetch".into())),
        ]);
        queue.send(&read()).await.unwrap();
        assert_eq!(queue.fetcher().calls(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_is_never_sent_twice_after_a_timeout_or_a_server_error() {
        for outcome in [
            Err(BridgeError::Timeout(Duration::from_secs(30))),
            Err(BridgeError::Network("connection reset".into())),
            status(500),
            status(504),
        ] {
            let queue = queue(vec![outcome]);
            assert!(queue.send(&write()).await.is_err());
            assert_eq!(queue.fetcher().calls(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn client_errors_are_not_retried() {
        for code in [400, 403, 404, 409] {
            let queue = queue(vec![status(code)]);
            let error = queue.send(&read()).await.unwrap_err();
            assert!(
                matches!(error, BridgeError::Http { status, .. } if status == code),
                "{error}"
            );
            assert_eq!(queue.fetcher().calls(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_expired_session_asks_for_a_sign_in() {
        for code in [401, 440] {
            let queue = queue(vec![status(code)]);
            let error = queue.send(&read()).await.unwrap_err();
            assert!(matches!(error, BridgeError::SignInRequired), "{error}");
            assert_eq!(queue.fetcher().calls(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn protocol_errors_are_not_retried() {
        let queue = queue(vec![Err(BridgeError::protocol("page crashed"))]);
        assert!(queue.send(&read()).await.is_err());
        assert_eq!(queue.fetcher().calls(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn the_error_message_comes_from_the_page_and_is_scrubbed() {
        let mut response = Response {
            status: 400,
            body: json!({"error": "bad", "debug": "Bearer abc.def.ghi"}),
            ..Response::default()
        };
        let error = queue(vec![Ok(response.clone())])
            .send(&read())
            .await
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("bad"), "{text}");
        assert!(!text.contains("abc.def.ghi"), "{text}");

        response.headers.insert(
            "x-owa-error".into(),
            "Microsoft.Exchange.Data.Storage.ObjectNotFoundException".into(),
        );
        let error = queue(vec![Ok(response)]).send(&read()).await.unwrap_err();
        assert!(
            error.to_string().contains("ObjectNotFoundException"),
            "{error}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_few_requests_run_at_once() {
        let fetcher = Scripted {
            hold: Duration::from_millis(100),
            ..Scripted::default()
        };
        let queue = Queue::new(fetcher, 3, RetryPolicy::default());
        let request = read();
        let sends = (0..10).map(|_| queue.send(&request));
        for outcome in futures_util::future::join_all(sends).await {
            outcome.unwrap();
        }
        assert_eq!(queue.fetcher().calls(), 10);
        assert_eq!(queue.fetcher().most_running.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_url_outside_outlook_web_is_refused_before_any_attempt() {
        let queue = queue(vec![]);
        assert!(
            queue
                .send(&Request::get("https://evil.example/"))
                .await
                .is_err()
        );
        assert_eq!(queue.fetcher().calls(), 0);
    }

    #[test]
    fn the_backoff_doubles_up_to_the_cap() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.backoff(1), Duration::from_millis(500));
        assert_eq!(policy.backoff(2), Duration::from_secs(1));
        assert_eq!(policy.backoff(3), Duration::from_secs(2));
        assert_eq!(policy.backoff(20), Duration::from_secs(30));
        assert_eq!(policy.backoff(u32::MAX), Duration::from_secs(30));
    }
}

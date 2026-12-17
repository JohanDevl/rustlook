//! What goes to the Outlook Web page and what comes back.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::BridgeError;
use crate::session::{MCAS_SUFFIX, OWA_HOSTS};

/// How long one attempt may take by default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Domains the page may be asked to fetch from, besides its own origin. Rustlook talks to
/// nothing but the Microsoft services Outlook Web itself uses.
const ALLOWED_DOMAINS: [&str; 4] = [
    "office.com",
    "office365.com",
    "cloud.microsoft",
    "office.net",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// One API call, run as a `fetch` inside the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    /// A path on the origin of the page (`/owa/service.svc?action=...`) or an absolute https
    /// URL on a Microsoft domain Outlook Web uses.
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Value>,
    /// Whether sending it twice is harmless. Reads are; a send or a move is not, and is only
    /// retried when the server says it did not process the call (429 or 503).
    pub idempotent: bool,
    pub timeout: Duration,
    /// A short name for logs, e.g. the action. Never mail content.
    pub label: String,
    /// Whether the page adds the headers of its own session (authorization and the like).
    /// Only possible for a path on the page's own origin; the values never reach Rust.
    pub with_session: bool,
    /// Whether the answer is bytes (a picture) rather than JSON. The page returns them as
    /// `{type, base64}` in [`Response::body`].
    pub binary: bool,
}

impl Request {
    fn new(method: Method, url: impl Into<String>, idempotent: bool) -> Self {
        let url = url.into();
        Request {
            method,
            label: url.split('?').next().unwrap_or_default().to_owned(),
            url,
            headers: BTreeMap::new(),
            body: None,
            idempotent,
            timeout: DEFAULT_TIMEOUT,
            with_session: false,
            binary: false,
        }
    }

    /// A read: retried on failures.
    pub fn get(url: impl Into<String>) -> Self {
        Request::new(Method::Get, url, true)
    }

    /// A `POST` that changes something: not retried unless the server refused to process it.
    pub fn post(url: impl Into<String>, body: Value) -> Self {
        Request::new(Method::Post, url, false).body(body)
    }

    /// A `POST` that only reads, as most Outlook Web actions are: retried on failures.
    pub fn post_read(url: impl Into<String>, body: Value) -> Self {
        Request::new(Method::Post, url, true).body(body)
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// A JSON body. It says so, unless the request already names its content type: a body
    /// sent without one would be read as plain text.
    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        let named = self
            .headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("content-type"));
        if !named {
            self.headers.insert(
                "Content-Type".to_owned(),
                "application/json; charset=utf-8".to_owned(),
            );
        }
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Asks the page to authenticate the call like its own.
    pub fn with_session(mut self) -> Self {
        self.with_session = true;
        self
    }

    /// Asks for the answer as bytes. See [`Request::binary`](Request#structfield.binary).
    pub fn binary(mut self) -> Self {
        self.binary = true;
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Refuses a URL that would make the page fetch from anywhere but Outlook Web and the
    /// Microsoft services it uses.
    pub fn check_url(&self) -> Result<(), BridgeError> {
        // The session of the page is only lent to calls on the page's own origin.
        let allowed = if self.with_session {
            self.url.starts_with('/') && is_allowed_url(&self.url)
        } else {
            is_allowed_url(&self.url)
        };
        if allowed {
            Ok(())
        } else {
            Err(BridgeError::protocol(format!(
                "refused to call a URL outside Outlook Web: {}",
                self.url.split('?').next().unwrap_or_default()
            )))
        }
    }
}

/// Whether the page may fetch `url`: a path on its own origin, or https on an allowed domain.
pub fn is_allowed_url(url: &str) -> bool {
    if url.starts_with('/') {
        // `//host/path` is a URL on another host, not a path.
        return !url.starts_with("//") && !url.contains('\\');
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().filter(|_| parsed.scheme() == "https") else {
        return false;
    };
    let host = host.strip_suffix(MCAS_SUFFIX).unwrap_or(host);
    OWA_HOSTS.contains(&host)
        || ALLOWED_DOMAINS.iter().any(|domain| {
            host.strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
        })
}

/// The answer to a [`Request`]. It never carries a cookie or an authorization header: the
/// page script only passes on a short list of harmless response headers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Response {
    pub status: u16,
    /// Lower-case names. Only `content-type`, `retry-after` and a few diagnostic headers.
    pub headers: BTreeMap<String, String>,
    /// The parsed body, `Null` when it was empty or not JSON.
    pub body: Value,
}

impl Response {
    pub fn ok(body: Value) -> Self {
        Response {
            status: 200,
            headers: BTreeMap::new(),
            body,
        }
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as `T`. A mismatch means Outlook Web changed its answer.
    pub fn json<T: DeserializeOwned>(self) -> Result<T, BridgeError> {
        serde_json::from_value(self.body).map_err(|error| BridgeError::Decode(error.to_string()))
    }

    /// The wait the server asked for, from `Retry-After` in seconds.
    pub fn retry_after(&self) -> Option<Duration> {
        self.headers
            .get("retry-after")?
            .trim()
            .parse::<u64>()
            .ok()
            .map(Duration::from_secs)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn paths_and_microsoft_hosts_are_allowed() {
        for url in [
            "/owa/service.svc?action=FindFolder",
            "/search/api/v2/query",
            "https://outlook.office.com/owa/service.svc",
            "https://outlook.cloud.microsoft/owa/service.svc",
            "https://substrate.office.com/search/api/v2/query",
            "https://attachments.office.net/owa/x",
            "https://outlook.office.com.mcas.ms/owa/service.svc",
        ] {
            assert!(is_allowed_url(url), "{url}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for url in [
            "//evil.example/owa/service.svc",
            "/\\evil.example/",
            "https://evil.example/owa/service.svc",
            "https://office.com.evil.example/",
            "https://eviloffice.com/",
            "https://office.com/",
            "http://outlook.office.com/owa/service.svc",
            "javascript:alert(1)",
            "data:text/plain,x",
            "owa/service.svc",
            "",
        ] {
            assert!(!is_allowed_url(url), "{url:?}");
        }
    }

    #[test]
    fn a_refused_url_is_reported_without_its_query() {
        let error = Request::get("https://evil.example/x?access=1")
            .check_url()
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("https://evil.example/x"), "{text}");
        assert!(!text.contains("access=1"), "{text}");
    }

    #[test]
    fn the_session_is_only_lent_to_paths_of_the_page() {
        assert!(
            Request::get("/owa/service.svc")
                .with_session()
                .check_url()
                .is_ok()
        );
        for url in [
            "https://substrate.office.com/search/api/v2/query",
            "https://outlook.office.com/owa/service.svc",
            "//evil.example/owa/service.svc",
        ] {
            assert!(
                Request::get(url).with_session().check_url().is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn reads_are_idempotent_and_writes_are_not() {
        assert!(Request::get("/a").idempotent);
        assert!(Request::post_read("/a", json!({})).idempotent);
        assert!(!Request::post("/a", json!({})).idempotent);
    }

    #[test]
    fn the_label_defaults_to_the_path_without_query() {
        assert_eq!(
            Request::get("/owa/service.svc?action=X&id=1").label,
            "/owa/service.svc"
        );
        assert_eq!(Request::get("/a").label("FindItem").label, "FindItem");
    }

    #[test]
    fn retry_after_is_read_in_seconds() {
        let mut response = Response::ok(Value::Null);
        assert_eq!(response.retry_after(), None);
        response.headers.insert("retry-after".into(), " 7 ".into());
        assert_eq!(response.retry_after(), Some(Duration::from_secs(7)));
        response
            .headers
            .insert("retry-after".into(), "Wed, 21 Oct 2026 07:28:00 GMT".into());
        assert_eq!(response.retry_after(), None);
    }

    #[test]
    fn a_body_of_the_wrong_shape_is_a_decode_error() {
        #[derive(Debug, serde::Deserialize)]
        struct Named {
            #[allow(dead_code)]
            name: String,
        }
        let error = Response::ok(json!({"other": 1}))
            .json::<Named>()
            .unwrap_err();
        assert!(matches!(error, BridgeError::Decode(_)), "{error}");
    }
}

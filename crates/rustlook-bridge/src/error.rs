use std::time::Duration;

use crate::redact::redact;

/// What can go wrong between Rust and the Outlook Web page.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// No usable web engine: WebView2 runtime missing, or no Chromium browser found.
    #[error("no web engine: {0}")]
    NoEngine(String),
    /// The engine runs, but the user has to sign in (first run or expired session).
    #[error("Microsoft 365 sign-in required")]
    SignInRequired,
    /// The DevTools connection failed or the page script threw.
    #[error("browser protocol error: {0}")]
    Protocol(String),
    /// Outlook Web answered with an HTTP error.
    #[error("HTTP {status} from Outlook Web: {message}")]
    Http {
        status: u16,
        message: String,
        retry_after: Option<Duration>,
    },
    /// Outlook Web took the call and refused it, e.g. `ErrorItemNotFound`.
    #[error("Outlook Web refused: {code}: {message}")]
    Service { code: String, message: String },
    /// The answer was not the JSON shape Rustlook expects: Outlook Web probably changed.
    #[error("unexpected answer from Outlook Web: {0}")]
    Decode(String),
    /// The page could not reach the server: offline, DNS, connection reset.
    #[error("network error: {0}")]
    Network(String),
    #[error("timed out after {0:?}")]
    Timeout(Duration),
}

impl BridgeError {
    /// A protocol error whose text is scrubbed of anything that looks like a credential.
    pub fn protocol(text: impl AsRef<str>) -> Self {
        BridgeError::Protocol(redact(text.as_ref()))
    }

    /// An HTTP error whose message is scrubbed of anything that looks like a credential.
    pub fn http(status: u16, message: impl AsRef<str>, retry_after: Option<Duration>) -> Self {
        BridgeError::Http {
            status,
            message: redact(message.as_ref()),
            retry_after,
        }
    }

    /// Whether the same call may succeed when sent again later.
    pub fn is_retryable(&self) -> bool {
        match self {
            BridgeError::Http { status, .. } => matches!(status, 408 | 429 | 500 | 502 | 503 | 504),
            BridgeError::Timeout(_) | BridgeError::Network(_) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttling_and_server_errors_are_retryable() {
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(
                BridgeError::http(status, "", None).is_retryable(),
                "{status}"
            );
        }
        for status in [400, 401, 403, 404] {
            assert!(
                !BridgeError::http(status, "", None).is_retryable(),
                "{status}"
            );
        }
        assert!(BridgeError::Timeout(Duration::from_secs(1)).is_retryable());
        assert!(!BridgeError::SignInRequired.is_retryable());
    }

    #[test]
    fn error_texts_never_carry_a_token() {
        let error = BridgeError::protocol("fetch failed with Authorization: Bearer abc.def.ghi");
        assert!(!error.to_string().contains("abc.def.ghi"), "{error}");
        let error = BridgeError::http(
            401,
            "bad token eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln",
            None,
        );
        assert!(!error.to_string().contains("eyJ"), "{error}");
    }
}

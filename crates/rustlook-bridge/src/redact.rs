//! Scrubbing of credentials from text before it is logged or written to disk.
//!
//! Rustlook never reads tokens or cookies on purpose, but error texts, page exceptions and the
//! network log of the discovery mode can carry them. Everything that leaves the bridge as free
//! text goes through [`redact`], and headers are filtered by name with
//! [`is_sensitive_header`].

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// What replaces a scrubbed value.
pub const REDACTED: &str = "[REDACTED]";

/// Header names whose value is always dropped, compared in lower case.
const SENSITIVE_HEADERS: [&str; 6] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-anchormailbox",
    "x-owa-canary",
];

/// Parts of a header or field name that mark its value as a credential.
const SENSITIVE_NAME_PARTS: [&str; 9] = [
    "token",
    "secret",
    "password",
    "passwd",
    "cookie",
    "canary",
    "authorization",
    "credential",
    "apikey",
];

/// Whether the value of header (or JSON field) `name` must never be logged or stored.
pub fn is_sensitive_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    SENSITIVE_HEADERS.contains(&name.as_str())
        || SENSITIVE_NAME_PARTS.iter().any(|part| name.contains(part))
}

/// `Name: value` or `"Name": "value"` for a sensitive header, up to the end of the line or of
/// the quoted string.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<name>\b(?:proxy-)?authorization|\b(?:set-)?cookie|\bx-anchormailbox|\bx-owa-canary)(?P<sep>["']?\s*[:=]\s*)(?P<value>"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\r\n]*)"#,
    )
    .expect("header pattern")
});

/// `Bearer <token>` anywhere.
static BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]+").expect("bearer pattern"));

/// A JSON Web Token, whole or cut off: base64url of `{"` starts with `eyJ`.
static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_-]{5,}(?:\.[A-Za-z0-9_-]*){0,2}").expect("JWT pattern")
});

/// `name=value` in a query string or form body, or `"name":"value"` in JSON, where the name
/// says it is a credential.
static PARAMETER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<name>\b[a-z0-9_.-]*(?:token|secret|password|passwd|canary|credential|apikey)[a-z0-9_.-]*)(?P<sep>["']?\s*[:=]\s*)(?P<value>"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^&\s"',;}]+)"#,
    )
    .expect("parameter pattern")
});

fn keep_quotes(value: &str) -> String {
    match value.chars().next() {
        Some(quote @ ('"' | '\'')) => format!("{quote}{REDACTED}{quote}"),
        _ => REDACTED.to_owned(),
    }
}

type Replacement = fn(&Captures<'_>) -> String;

fn named_value(captures: &Captures<'_>) -> String {
    format!(
        "{}{}{}",
        &captures["name"],
        &captures["sep"],
        keep_quotes(&captures["value"])
    )
}

fn bearer(_: &Captures<'_>) -> String {
    format!("Bearer {REDACTED}")
}

fn whole(_: &Captures<'_>) -> String {
    REDACTED.to_owned()
}

/// `text` without anything that looks like a credential: `Authorization` and `Cookie` headers,
/// bearer tokens, JSON Web Tokens and token-like parameters.
pub fn redact(text: &str) -> String {
    redact_cow(text).into_owned()
}

/// [`redact`] that does not allocate when there is nothing to scrub.
pub fn redact_cow(text: &str) -> Cow<'_, str> {
    let passes: [(&Regex, Replacement); 4] = [
        (&HEADER, named_value),
        (&PARAMETER, named_value),
        (&BEARER, bearer),
        (&JWT, whole),
    ];
    let mut current = Cow::Borrowed(text);
    for (pattern, replacement) in passes {
        if let Cow::Owned(changed) = pattern.replace_all(&current, replacement) {
            current = Cow::Owned(changed);
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    const JWT_SAMPLE: &str =
        "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJl";

    #[test]
    fn plain_text_is_left_alone_without_allocating() {
        let text = "FindItem answered 200 in 84 ms for folder inbox";
        assert!(matches!(redact_cow(text), Cow::Borrowed(_)));
        assert_eq!(redact(text), text);
    }

    #[test]
    fn bearer_tokens_are_scrubbed() {
        let scrubbed = redact("sent with Bearer abc123.DEF-456_ghi~+/= to the page");
        assert_eq!(scrubbed, "sent with Bearer [REDACTED] to the page");
        assert!(!redact("bearer SECRETVALUE").contains("SECRETVALUE"));
    }

    #[test]
    fn json_web_tokens_are_scrubbed_even_cut_off() {
        assert_eq!(
            redact(&format!("token was {JWT_SAMPLE}!")),
            "token was [REDACTED]!"
        );
        let cut_off = &JWT_SAMPLE[..40];
        assert!(!redact(&format!("got {cut_off}")).contains("eyJ"));
    }

    #[test]
    fn authorization_and_cookie_headers_lose_their_value() {
        let text = "GET /owa/service.svc\r\nAuthorization: MSAuth1.0 usertoken=\"abc\", type=\"MSACT\"\r\nCookie: OutlookSession=xyz; ClientId=123\r\nAccept: */*";
        let scrubbed = redact(text);
        assert_eq!(
            scrubbed,
            "GET /owa/service.svc\r\nAuthorization: [REDACTED]\r\nCookie: [REDACTED]\r\nAccept: */*"
        );
    }

    #[test]
    fn headers_in_json_lose_their_value_and_stay_valid_json() {
        let text = r#"{"Authorization":"Bearer abc.def","cookie": "a=b; c=d","X-AnchorMailbox":"PUID:1@2","Accept":"*/*"}"#;
        let scrubbed = redact(text);
        let parsed: serde_json::Value = serde_json::from_str(&scrubbed).unwrap();
        assert_eq!(parsed["Authorization"], REDACTED);
        assert_eq!(parsed["cookie"], REDACTED);
        assert_eq!(parsed["X-AnchorMailbox"], REDACTED);
        assert_eq!(parsed["Accept"], "*/*");
    }

    #[test]
    fn set_cookie_and_canary_are_scrubbed() {
        let scrubbed = redact("Set-Cookie: X-OWA-CANARY=abcdef; path=/\nX-OWA-CANARY: abcdef");
        assert!(!scrubbed.contains("abcdef"), "{scrubbed}");
    }

    #[test]
    fn token_parameters_in_urls_and_forms_are_scrubbed() {
        let scrubbed = redact(
            "wss://example.invalid/notify?access_token=SECRET1&cid=42 grant_type=refresh_token&refresh_token=SECRET2&client_secret=SECRET3",
        );
        for secret in ["SECRET1", "SECRET2", "SECRET3"] {
            assert!(!scrubbed.contains(secret), "{scrubbed}");
        }
        assert!(scrubbed.contains("cid=42"), "{scrubbed}");
    }

    #[test]
    fn token_fields_in_json_are_scrubbed() {
        let scrubbed = redact(r#"{"accessToken":"SECRET","expiresIn":3600,"password": "hunter2"}"#);
        let parsed: serde_json::Value = serde_json::from_str(&scrubbed).unwrap();
        assert_eq!(parsed["accessToken"], REDACTED);
        assert_eq!(parsed["password"], REDACTED);
        assert_eq!(parsed["expiresIn"], 3600);
    }

    #[test]
    fn sensitive_header_names() {
        for name in [
            "Authorization",
            "cookie",
            "Set-Cookie",
            "X-AnchorMailbox",
            "X-OWA-CANARY",
            "x-ms-token-aad-access-token",
            "X-Client-Secret",
        ] {
            assert!(is_sensitive_header(name), "{name}");
        }
        for name in [
            "Accept",
            "Content-Type",
            "Action",
            "X-Req-Source",
            "Retry-After",
        ] {
            assert!(!is_sensitive_header(name), "{name}");
        }
    }
}

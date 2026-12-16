use serde::{Deserialize, Serialize};

/// The state of the Microsoft 365 session held by the web engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// No session: the user has to sign in.
    #[default]
    SignedOut,
    /// The sign-in window is open, or the page is loading after a sign-in.
    SigningIn,
    /// Outlook Web is loaded and answers API calls.
    SignedIn,
    /// There was a session, but Microsoft asks to sign in again.
    Expired,
}

impl SessionState {
    /// Whether API calls can go out.
    pub fn is_usable(self) -> bool {
        self == SessionState::SignedIn
    }

    /// Whether the UI should offer the sign-in window.
    pub fn needs_sign_in(self) -> bool {
        matches!(self, SessionState::SignedOut | SessionState::Expired)
    }
}

/// The hosts that serve Outlook Web for work accounts.
pub const OWA_HOSTS: [&str; 3] = [
    "outlook.office.com",
    "outlook.office365.com",
    "outlook.cloud.microsoft",
];

/// Defender for Cloud Apps (Conditional Access App Control) proxies a host as `<host>.mcas.ms`.
pub const MCAS_SUFFIX: &str = ".mcas.ms";

/// What the page of the engine shows, judged by its URL alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageLocation {
    /// Outlook Web itself. The session may still have to be checked with a call.
    Owa,
    /// Another https page: Microsoft's sign-in, or the identity provider of the organization.
    SignIn,
    /// Not a web page yet: blank, loading, or a browser error page.
    Other,
}

/// Where `url` is. The host has to match exactly: a look-alike host is not Outlook Web.
pub fn classify_url(url: &str) -> PageLocation {
    let Ok(parsed) = url::Url::parse(url) else {
        return PageLocation::Other;
    };
    let Some(host) = parsed.host_str().filter(|_| parsed.scheme() == "https") else {
        return PageLocation::Other;
    };
    let host = host.strip_suffix(MCAS_SUFFIX).unwrap_or(host);
    if OWA_HOSTS.contains(&host) {
        PageLocation::Owa
    } else {
        PageLocation::SignIn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_signed_in_session_is_usable() {
        assert!(SessionState::SignedIn.is_usable());
        for state in [
            SessionState::SignedOut,
            SessionState::SigningIn,
            SessionState::Expired,
        ] {
            assert!(!state.is_usable(), "{state:?}");
        }
    }

    #[test]
    fn signed_out_and_expired_need_a_sign_in() {
        assert!(SessionState::SignedOut.needs_sign_in());
        assert!(SessionState::Expired.needs_sign_in());
        assert!(!SessionState::SigningIn.needs_sign_in());
        assert!(!SessionState::SignedIn.needs_sign_in());
    }

    #[test]
    fn serializes_as_snake_case() {
        assert_eq!(
            serde_json::to_string(&SessionState::SignedOut).unwrap(),
            "\"signed_out\""
        );
    }

    #[test]
    fn outlook_web_hosts_are_recognised_exactly() {
        for url in [
            "https://outlook.office.com/mail/",
            "https://outlook.office.com/mail/inbox/id/AAQk",
            "https://outlook.office365.com/owa/",
            "https://outlook.cloud.microsoft/mail/",
            "https://outlook.office.com.mcas.ms/mail/",
        ] {
            assert_eq!(classify_url(url), PageLocation::Owa, "{url}");
        }
        for url in [
            "https://outlook.office.com.evil.example/mail/",
            "https://evil-outlook.office.com.example/",
            "https://notoutlook.office.com/mail/",
            "https://evil.mcas.ms/",
        ] {
            assert_eq!(classify_url(url), PageLocation::SignIn, "{url}");
        }
    }

    #[test]
    fn any_other_https_page_is_part_of_the_sign_in() {
        for url in [
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=x",
            "https://login.live.com/",
            "https://adfs.example.com/adfs/ls/",
            "https://example.okta.com/app/office365/sso/wsfed/passive",
        ] {
            assert_eq!(classify_url(url), PageLocation::SignIn, "{url}");
        }
    }

    #[test]
    fn blank_error_and_plain_http_pages_are_neither() {
        for url in [
            "",
            "about:blank",
            "chrome-error://chromewebdata/",
            "data:text/html,hello",
            "http://outlook.office.com/mail/",
        ] {
            assert_eq!(classify_url(url), PageLocation::Other, "{url:?}");
        }
    }
}

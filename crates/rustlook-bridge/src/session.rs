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
}

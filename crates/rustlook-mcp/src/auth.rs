//! Who may talk to the server: a program of this computer that has the token. A web page
//! cannot, even one whose name was made to point here: `Host` and `Origin` are checked.

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN};
use axum::http::{HeaderMap, HeaderName, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use subtle::ConstantTimeEq as _;

#[derive(Clone)]
pub struct Door {
    pub port: u16,
    pub token: String,
}

impl Door {
    pub fn hosts(&self) -> Vec<String> {
        ["127.0.0.1", "localhost"]
            .map(|host| format!("{host}:{}", self.port))
            .into()
    }

    pub fn origins(&self) -> Vec<String> {
        self.hosts()
            .into_iter()
            .map(|host| format!("http://{host}"))
            .collect()
    }

    fn check(&self, headers: &HeaderMap) -> Result<(), StatusCode> {
        let local = text(headers, HOST).is_some_and(|host| self.hosts().iter().any(|h| h == host));
        let same_origin = !headers.contains_key(ORIGIN)
            || text(headers, ORIGIN).is_some_and(|from| self.origins().iter().any(|o| o == from));
        if !local || !same_origin {
            return Err(StatusCode::FORBIDDEN);
        }
        let known = !self.token.is_empty()
            && text(headers, AUTHORIZATION)
                .and_then(|value| value.strip_prefix("Bearer "))
                .is_some_and(|token| token.as_bytes().ct_eq(self.token.as_bytes()).into());
        known.then_some(()).ok_or(StatusCode::UNAUTHORIZED)
    }
}

fn text(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

pub async fn guard(State(door): State<Door>, request: Request<Body>, next: Next) -> Response {
    match door.check(request.headers()) {
        Ok(()) => next.run(request).await,
        Err(status) => status.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn check(token: &str, headers: &[(HeaderName, &str)]) -> Result<(), StatusCode> {
        let door = Door {
            port: 40725,
            token: token.to_owned(),
        };
        let headers = headers
            .iter()
            .map(|(name, value)| (name.clone(), HeaderValue::from_str(value).unwrap()))
            .collect();
        door.check(&headers)
    }

    #[test]
    fn a_local_program_with_the_token_comes_in() {
        for host in ["127.0.0.1:40725", "localhost:40725"] {
            let headers = [(HOST, host), (AUTHORIZATION, "Bearer secret")];
            assert_eq!(check("secret", &headers), Ok(()), "{host}");
        }
    }

    #[test]
    fn a_web_page_stays_out_even_with_the_token() {
        let token = (AUTHORIZATION, "Bearer secret");
        for host in ["127.0.0.1", "localhost:1", "evil.example:40725"] {
            let headers = [(HOST, host), token.clone()];
            assert_eq!(check("secret", &headers), Err(StatusCode::FORBIDDEN));
        }
        for origin in ["https://evil.example", "null", "https://localhost:40725"] {
            let headers = [(HOST, "localhost:40725"), (ORIGIN, origin), token.clone()];
            assert_eq!(check("secret", &headers), Err(StatusCode::FORBIDDEN));
        }
        assert_eq!(check("secret", &[token]), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn only_the_exact_token_opens() {
        let host = (HOST, "127.0.0.1:40725");
        for value in ["Bearer secre", "Bearer secrets", "bearer secret", "secret"] {
            let headers = [host.clone(), (AUTHORIZATION, value)];
            assert_eq!(check("secret", &headers), Err(StatusCode::UNAUTHORIZED));
        }
        assert_eq!(
            check("secret", std::slice::from_ref(&host)),
            Err(StatusCode::UNAUTHORIZED)
        );
        // Without a token of its own, the server opens to nobody.
        let headers = [host, (AUTHORIZATION, "Bearer ")];
        assert_eq!(check("", &headers), Err(StatusCode::UNAUTHORIZED));
    }
}

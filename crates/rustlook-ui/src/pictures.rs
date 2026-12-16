//! Fetching the remote pictures of a message, once the user has asked for them.
//!
//! This is the only network access Rustlook has outside the Outlook Web page, and it has
//! nothing to do with the mailbox: no cookie, no credential and no referrer ever goes with
//! these requests. The reading pane only asks for a picture after "Show pictures" (or for a
//! trusted sender); blocked pictures never reach this code.
//!
//! The requests are kept harmless: `GET` only, `http` and `https` only, a size limit, a
//! deadline, and no request to this computer or to the local network, which a mail has no
//! business reaching.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::time::Duration;

use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Request, Response, Url};

/// No picture of a mail needs more.
const MAX_BYTES: u64 = 15 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: u32 = 5;
/// Says nothing about the user or the version.
const USER_AGENT: &str = "Rustlook";

/// Whether `address` is this computer or a private network.
fn is_local_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // Carrier-grade NAT, 100.64.0.0/10.
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                // Unique local fc00::/7 and link-local fe80::/10.
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6.to_ipv4_mapped().is_some_and(|v4| is_local_address(IpAddr::V4(v4)))
        }
    }
}

/// Why a picture is not fetched, or `None` when it may be.
fn refusal(url: &str, allow_local: bool) -> Option<&'static str> {
    let Ok(url) = Url::parse(url) else {
        return Some("not a URL");
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Some("only http and https pictures are fetched");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("a picture URL carries no credentials");
    }
    let Some(host) = url.host_str() else {
        return Some("no host");
    };
    if allow_local {
        return None;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let local_name = host.eq_ignore_ascii_case("localhost")
        || host.to_lowercase().ends_with(".localhost")
        || host.to_lowercase().ends_with(".local")
        || !host.contains('.') && host.parse::<IpAddr>().is_err();
    let local_address = host.parse::<IpAddr>().is_ok_and(is_local_address);
    (local_name || local_address).then_some("pictures are not fetched from the local network")
}

/// The HTTP client GPUI loads pictures with.
pub struct PictureClient {
    agent: ureq::Agent,
    user_agent: HeaderValue,
    allow_local: bool,
}

impl PictureClient {
    pub fn new() -> Self {
        PictureClient::build(false)
    }

    fn build(allow_local: bool) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .max_redirects(MAX_REDIRECTS)
            .user_agent(USER_AGENT)
            // A missing picture is an answer like another, not an error to log.
            .http_status_as_error(false)
            .build()
            .into();
        PictureClient {
            agent,
            user_agent: HeaderValue::from_static(USER_AGENT),
            allow_local,
        }
    }

    /// A client that also fetches from this computer, for the tests.
    #[cfg(test)]
    fn for_tests() -> Self {
        PictureClient::build(true)
    }
}

impl Default for PictureClient {
    fn default() -> Self {
        PictureClient::new()
    }
}

fn fetch(agent: &ureq::Agent, url: &str) -> anyhow::Result<Response<AsyncBody>> {
    let mut answer = agent.get(url).call()?;
    let status = answer.status().as_u16();
    let content_type = answer
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = answer
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()?;
    let mut response = Response::builder().status(status);
    if let Some(content_type) = content_type {
        response = response.header("content-type", content_type);
    }
    Ok(response.body(AsyncBody::from(bytes))?)
}

impl HttpClient for PictureClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Response<AsyncBody>>> + Send + 'static>> {
        let url = request.uri().to_string();
        if request.method() != Method::GET {
            return Box::pin(async { Err(anyhow::anyhow!("only pictures are fetched")) });
        }
        if let Some(reason) = refusal(&url, self.allow_local) {
            return Box::pin(async move { Err(anyhow::anyhow!(reason)) });
        }
        let agent = self.agent.clone();
        // The request blocks: it runs on the threads the engine runtime keeps for that.
        let fetching = crate::state::runtime().spawn_blocking(move || fetch(&agent, &url));
        Box::pin(async move { fetching.await? })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn only_web_pictures_from_outside_are_fetched() {
        for url in [
            "https://cdn.example.net/hero.jpg",
            "http://example.com/a.png?x=1",
            "https://93.184.216.34/a.png",
            "https://[2606:2800:220:1:248:1893:25c8:1946]/a.png",
        ] {
            assert_eq!(refusal(url, false), None, "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "ftp://example.com/a.png",
            "data:image/png;base64,AAAA",
            "javascript:alert(1)",
            "not a url",
            "https://user:secret@example.com/a.png",
            "http://localhost/a.png",
            "http://app.localhost:8080/a.png",
            "http://printer.local/a.png",
            "http://intranet/a.png",
            "http://127.0.0.1:9222/json",
            "http://10.0.0.5/a.png",
            "http://192.168.1.1/a.png",
            "http://172.16.4.4/a.png",
            "http://169.254.169.254/latest/meta-data",
            "http://100.64.0.1/a.png",
            "http://0.0.0.0/a.png",
            "http://[::1]/a.png",
            "http://[fd00::1]/a.png",
            "http://[fe80::1]/a.png",
            "http://[::ffff:127.0.0.1]/a.png",
        ] {
            assert!(refusal(url, false).is_some(), "{url}");
        }
    }

    /// Serves one answer to one request, and hands back what the request was.
    fn serve_once(answer: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/picture.png", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(&answer).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (url, server)
    }

    fn get(client: &PictureClient, url: &str) -> anyhow::Result<(u16, Option<String>, Vec<u8>)> {
        let request = Request::builder()
            .method(Method::GET)
            .uri(url)
            .body(AsyncBody::empty())?;
        let response = crate::state::runtime().block_on(client.send(request))?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut bytes = Vec::new();
        let mut body = response.into_body();
        crate::state::runtime().block_on(async {
            use gpui_kit::http_client::Inner;
            if let Inner::Bytes(cursor) = &mut body.0 {
                bytes = cursor.get_ref().to_vec();
            }
        });
        Ok((status, content_type, bytes))
    }

    #[test]
    fn a_picture_is_fetched_without_anything_that_identifies_the_user() {
        let body = b"\x89PNG fake picture".to_vec();
        let mut answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        answer.extend_from_slice(&body);
        let (url, server) = serve_once(answer);

        let (status, content_type, bytes) = get(&PictureClient::for_tests(), &url).unwrap();
        assert_eq!(status, 200);
        assert_eq!(content_type.as_deref(), Some("image/png"));
        assert_eq!(bytes, body);

        let request = server.join().unwrap().to_lowercase();
        assert!(
            request.starts_with("get /picture.png http/1.1"),
            "{request}"
        );
        assert!(request.contains("user-agent: rustlook\r\n"), "{request}");
        for header in ["cookie:", "authorization:", "referer:"] {
            assert!(!request.contains(header), "{header} in {request}");
        }
    }

    #[test]
    fn a_missing_picture_is_an_answer_and_a_local_one_is_refused() {
        let (url, server) = serve_once(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        );
        let (status, _, bytes) = get(&PictureClient::for_tests(), &url).unwrap();
        assert_eq!((status, bytes.len()), (404, 0));
        server.join().unwrap();

        // The real client never talks to this computer.
        let error = get(&PictureClient::new(), "http://127.0.0.1:9/a.png").unwrap_err();
        assert!(error.to_string().contains("local network"), "{error}");
    }

    #[test]
    fn nothing_but_a_get_goes_out() {
        let request = Request::builder()
            .method(Method::POST)
            .uri("https://example.com/collect")
            .body(AsyncBody::empty())
            .unwrap();
        let error = crate::state::runtime()
            .block_on(PictureClient::new().send(request))
            .err()
            .expect("a POST is refused");
        assert!(error.to_string().contains("only pictures"), "{error}");
    }
}

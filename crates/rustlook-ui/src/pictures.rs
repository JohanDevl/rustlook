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
pub(crate) const USER_AGENT: &str = "Rustlook";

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
            // Redirects are followed by `fetch`, one checked hop at a time.
            .max_redirects(0)
            .max_redirects_will_error(false)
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

/// Whether the name in `url` leads to this computer or to the local network once resolved.
/// A name that does not resolve is left for the request to fail on.
fn resolves_locally(url: &Url) -> bool {
    use std::net::ToSocketAddrs;
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (host, port)
        .to_socket_addrs()
        .is_ok_and(|mut addresses| addresses.any(|address| is_local_address(address.ip())))
}

/// Why the real client does not go to `url`, or `None` when it may.
fn outside_only(url: &Url) -> Option<&'static str> {
    refusal(url.as_str(), false).or_else(|| {
        resolves_locally(url).then_some("pictures are not fetched from the local network")
    })
}

/// Fetches `url`, following redirects by hand so that `check` sees each hop like the first:
/// a picture on the web must not be a detour to the local network.
fn fetch(
    agent: &ureq::Agent,
    url: &str,
    check: &dyn Fn(&Url) -> Option<&'static str>,
) -> anyhow::Result<Response<AsyncBody>> {
    let mut url = Url::parse(url)?;
    for _ in 0..=MAX_REDIRECTS {
        if let Some(reason) = check(&url) {
            anyhow::bail!(reason);
        }
        let mut answer = agent.get(url.as_str()).call()?;
        let status = answer.status();
        let header = |name: &str| {
            answer
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        if status.is_redirection()
            && let Some(location) = header("location")
        {
            url = url.join(&location)?;
            continue;
        }
        let content_type = header("content-type");
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()?;
        let mut response = Response::builder().status(status.as_u16());
        if let Some(content_type) = content_type {
            response = response.header("content-type", content_type);
        }
        return Ok(response.body(AsyncBody::from(bytes))?);
    }
    anyhow::bail!("too many redirects")
}

/// The kind of picture `bytes` are, from how they start. What a server says about its own
/// answer is not trusted: only real bitmaps are ever put in a page.
fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

/// Fetches a picture of a message from the web, under the rules of this module, and gives
/// it back as a `data:` URL. Blocks: call it off the UI thread.
pub fn fetch_as_data_url(url: &str) -> anyhow::Result<String> {
    use gpui_kit::http_client::Inner;
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| PictureClient::new().agent);
    let response = fetch(agent, url, &outside_only)?;
    anyhow::ensure!(
        response.status().is_success(),
        "the server answered {}",
        response.status()
    );
    let Inner::Bytes(bytes) = response.into_body().0 else {
        anyhow::bail!("no content");
    };
    let bytes = bytes.into_inner();
    let kind = picture_type(&bytes).ok_or_else(|| anyhow::anyhow!("not a picture"))?;
    Ok(rustlook_core::attachments::data_url(kind, &bytes))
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
        let allow_local = self.allow_local;
        // The request blocks: it runs on the threads the engine runtime keeps for that.
        let fetching = crate::state::runtime().spawn_blocking(move || {
            if allow_local {
                fetch(&agent, &url, &|url| refusal(url.as_str(), true))
            } else {
                fetch(&agent, &url, &outside_only)
            }
        });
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
    fn a_redirect_is_followed_but_never_into_the_local_network() {
        // A picture that moved: the client follows.
        let body = b"moved picture".to_vec();
        let mut answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/gif\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        answer.extend_from_slice(&body);
        let (target, target_server) = serve_once(answer);
        let (url, server) = serve_once(
            format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .into_bytes(),
        );
        let (status, content_type, bytes) = get(&PictureClient::for_tests(), &url).unwrap();
        assert_eq!((status, content_type.as_deref()), (200, Some("image/gif")));
        assert_eq!(bytes, body);
        server.join().unwrap();
        target_server.join().unwrap();

        // A redirect is checked like the first URL. Here the first hop is let through, as a
        // server on the web would be, and the rule of the real client judges the second.
        let (url, server) = serve_once(
            b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        );
        let first = Url::parse(&url).unwrap();
        let agent = PictureClient::new().agent;
        let error = fetch(&agent, &url, &|hop| {
            if *hop == first {
                None
            } else {
                outside_only(hop)
            }
        })
        .err()
        .expect("the detour is refused");
        assert!(error.to_string().contains("local network"), "{error}");
        server.join().unwrap();

        // A name that resolves to this computer is refused too.
        assert!(resolves_locally(
            &Url::parse("http://localhost:1/x").unwrap()
        ));
        assert!(!resolves_locally(
            &Url::parse("http://93.184.216.34/x").unwrap()
        ));
    }

    #[test]
    fn only_real_bitmaps_count_as_pictures() {
        assert_eq!(picture_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(picture_type(b"\xff\xd8\xff\xe0...."), Some("image/jpeg"));
        assert_eq!(picture_type(b"GIF89a...."), Some("image/gif"));
        assert_eq!(
            picture_type(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            Some("image/webp")
        );
        assert_eq!(picture_type(b"BM...."), Some("image/bmp"));
        for other in [
            &b"<svg onload=alert(1)>"[..],
            b"<html>",
            b"",
            b"%PDF-1.7",
            b"RIFF....WAVE",
        ] {
            assert_eq!(picture_type(other), None);
        }
        // A local address is refused before anything is asked.
        let error = fetch_as_data_url("http://127.0.0.1:9/a.png").unwrap_err();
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

//! `rustlook-dev engine-check`: proves that the web engine of this machine works, without any
//! Microsoft account. It starts the engine on a page served from `127.0.0.1`, runs calls
//! through the injected script, hides and shows the window, and stops the engine.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::page::{Fetch, Page};
use rustlook_bridge::queue::{Queue, RetryPolicy};
use rustlook_bridge::{BridgeError, Request};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    /// Keeps the window open for this long before stopping, to look at it.
    pub linger: Duration,
}

/// A tiny HTTP server standing in for Outlook Web.
struct TestSite {
    port: u16,
    throttled: Arc<AtomicUsize>,
}

impl TestSite {
    async fn start() -> anyhow::Result<TestSite> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let throttled = Arc::new(AtomicUsize::new(0));
        let counter = throttled.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, counter.clone()));
            }
        });
        Ok(TestSite { port, throttled })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }
}

async fn serve(mut stream: TcpStream, throttled: Arc<AtomicUsize>) {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut read = 0;
    // Enough for the request line and headers; the test bodies are tiny.
    while read < buffer.len() {
        match stream.read(&mut buffer[read..]).await {
            Ok(0) | Err(_) => return,
            Ok(count) => read += count,
        }
        if buffer[..read]
            .windows(4)
            .any(|window| window == b"\r\n\r\n")
        {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buffer[..read]).into_owned();
    let mut request_line = head.lines().next().unwrap_or_default().split(' ');
    let method = request_line.next().unwrap_or_default();
    let path = request_line.next().unwrap_or_default();
    let (status, extra_headers, content_type, body) = match path {
        "/" => (
            "200 OK",
            String::new(),
            "text/html",
            "<!doctype html><title>Rustlook engine check</title><h1>Rustlook engine check</h1>"
                .to_owned(),
        ),
        "/json" => (
            "200 OK",
            "Set-Cookie: probe=secret-cookie-value; Path=/\r\n".to_owned(),
            "application/json",
            json!({"ok": true, "method": method}).to_string(),
        ),
        "/throttle" => {
            if throttled.fetch_add(1, Ordering::SeqCst) == 0 {
                (
                    "429 Too Many Requests",
                    "Retry-After: 1\r\n".to_owned(),
                    "application/json",
                    json!({"error": "slow down"}).to_string(),
                )
            } else {
                (
                    "200 OK",
                    String::new(),
                    "application/json",
                    json!({"ok": true}).to_string(),
                )
            }
        }
        "/expired" => (
            "440 Login Timeout",
            String::new(),
            "text/plain",
            String::new(),
        ),
        _ => (
            "404 Not Found",
            String::new(),
            "text/plain",
            "not found".to_owned(),
        ),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra_headers}Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn step(text: &str) {
    println!("  ok  {text}");
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let site = TestSite::start().await?;
    let profile = tempfile::tempdir().context("no temporary folder for the profile")?;
    let mut config = EngineConfig::new(profile.path().join("profile"));
    config.kind = options.kind;
    config.browser_path = options.browser_path;
    config.start_url = site.url();
    let engine = engine::create(config);

    println!("engine check on {}", site.url());
    engine.start().await.context("the engine did not start")?;
    step("engine started");
    let outcome = checks(&*engine, &site, options.linger).await;
    let stopped = engine.stop().await;
    outcome?;
    stopped.context("the engine did not stop")?;
    ensure!(
        !engine.is_running().await,
        "the engine still runs after stop"
    );
    step("engine stopped");
    println!("engine check passed");
    Ok(())
}

async fn checks(
    engine: &dyn engine::Engine,
    site: &TestSite,
    linger: Duration,
) -> anyhow::Result<()> {
    ensure!(engine.is_running().await, "the engine does not answer");

    // The page may still be on about:blank right after the start.
    let page = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (channel, _) = engine.open_page(false).await?;
            let page = Page::attach(channel).await?;
            if page.url().await?.starts_with(&site.url()) {
                break page;
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "the page never reached {}",
                site.url()
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    step("page opened and DevTools channel attached");

    ensure!(
        page.script_version().await? == Some(u64::from(rustlook_bridge::page::SCRIPT_VERSION)),
        "the injected script is missing"
    );
    step("script injected");

    let response = page.fetch(&Request::get("/json")).await?;
    ensure!(
        response.status == 200,
        "GET /json answered {}",
        response.status
    );
    ensure!(
        response.body == json!({"ok": true, "method": "GET"}),
        "unexpected body {}",
        response.body
    );
    let leaked = format!("{response:?}");
    ensure!(
        !leaked.to_lowercase().contains("cookie") && !leaked.contains("secret-cookie-value"),
        "a cookie came back from the page: {leaked}"
    );
    step("fetch runs in the page and returns JSON, without cookies");

    let response = page
        .fetch(&Request::post_read("/json", json!({"hello": "world"})))
        .await?;
    ensure!(
        response.body["method"] == "POST",
        "unexpected body {}",
        response.body
    );
    step("POST with a JSON body");

    let queue = Queue::new(page.clone(), 4, RetryPolicy::default());
    let started = std::time::Instant::now();
    let response = queue.send(&Request::get("/throttle")).await?;
    ensure!(
        response.status == 200,
        "the throttled call ended with {}",
        response.status
    );
    ensure!(
        site.throttled.load(Ordering::SeqCst) == 2,
        "the throttled call was not retried once"
    );
    ensure!(
        started.elapsed() >= Duration::from_secs(1),
        "Retry-After was not respected ({:?})",
        started.elapsed()
    );
    step("429 with Retry-After is retried after the wait");

    match queue.send(&Request::get("/expired")).await {
        Err(BridgeError::SignInRequired) => {
            step("an expired session is reported as sign-in required")
        }
        other => bail!("HTTP 440 gave {other:?}"),
    }

    match page.fetch(&Request::get("https://example.com/")).await {
        Err(BridgeError::Protocol(_)) => step("a URL outside Outlook Web is refused"),
        other => bail!("a foreign URL gave {other:?}"),
    }

    engine.hide().await.context("hide")?;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let response = page.fetch(&Request::get("/json")).await?;
    ensure!(
        response.status == 200,
        "the hidden page answered {}",
        response.status
    );
    step("the hidden page keeps answering");

    engine.show().await.context("show")?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let response = page.fetch(&Request::get("/json")).await?;
    ensure!(
        response.status == 200,
        "the shown page answered {}",
        response.status
    );
    step("the window comes back");

    if !linger.is_zero() {
        println!("  ..  window stays open for {linger:?}");
        tokio::time::sleep(linger).await;
    }
    Ok(())
}

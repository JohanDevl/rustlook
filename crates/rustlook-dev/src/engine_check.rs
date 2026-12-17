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

/// What the test page authenticates its own calls with. Rustlook must be able to make calls
/// that carry it, and must never get it back.
const SESSION_SECRET: &str = "engine-check-secret";
const SESSION_AUTHORIZATION: &str = "Bearer engine-check-secret";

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
        // Stands in for Outlook Web's API: only calls that carry the page's session pass.
        path if path.starts_with("/owa/service.svc") => {
            let header = |name: &str| {
                head.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.trim()
                        .eq_ignore_ascii_case(name)
                        .then(|| value.trim().to_owned())
                })
            };
            if header("authorization").as_deref() == Some(SESSION_AUTHORIZATION) {
                (
                    "200 OK",
                    String::new(),
                    "application/json",
                    json!({
                        "authorized": true,
                        "anchored": header("x-anchormailbox").is_some(),
                        "action": header("action"),
                        // Some answers of Outlook Web carry tokens: they must not come back.
                        "Settings": {"FirstDownloadToken": "engine-check-download-token"},
                    })
                    .to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    String::new(),
                    "application/json",
                    json!({"authorized": false}).to_string(),
                )
            }
        }
        // A session cookie, as the Microsoft sign-in sets when it may not persist.
        "/set-session" => (
            "200 OK",
            "Set-Cookie: engine-check-session=1; Path=/; HttpOnly\r\n".to_owned(),
            "application/json",
            json!({"ok": true}).to_string(),
        ),
        "/has-session" => (
            "200 OK",
            String::new(),
            "application/json",
            json!({"session": head.to_lowercase().contains("engine-check-session=1")}).to_string(),
        ),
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

/// The page authenticates its calls with headers of its own; Rustlook's calls borrow them
/// inside the page, and they never come back.
async fn session_checks(page: &Page) -> anyhow::Result<()> {
    let api = || {
        Request::post_read("/owa/service.svc?action=Probe", json!({}))
            .header("Action", "Probe")
            .with_session()
    };
    ensure!(
        !page.session().await?.ready,
        "a session before the page made any call"
    );
    match page.fetch(&api()).await {
        Err(BridgeError::SignInRequired) => {
            step("without a session of the page, a call asks for a sign-in")
        }
        other => bail!("a call without session gave {other:?}"),
    }

    // The page makes a call of its own, as Outlook Web does all the time.
    let own_call = format!(
        "fetch('/owa/service.svc?action=Boot', {{method: 'POST', headers: {{'Authorization': '{SESSION_AUTHORIZATION}', 'X-AnchorMailbox': 'PUID:engine-check', 'Action': 'Boot'}}}}).then(response => response.status)"
    );
    let status = page.channel().evaluate(&own_call).await?;
    ensure!(
        status == json!(200),
        "the page's own call answered {status}"
    );
    ensure!(
        page.session().await?.ready,
        "the page's call was not noticed"
    );

    let response = page.fetch(&api()).await?;
    ensure!(
        response.status == 200,
        "the call with the page's session answered {}",
        response.status
    );
    ensure!(
        response.body
            == json!({
                "authorized": true,
                "anchored": true,
                "action": "Probe",
                "Settings": {"FirstDownloadToken": "[REDACTED]"},
            }),
        "unexpected answer {}",
        response.body
    );
    step("a call borrows the session of the page");

    let visible = page
        .channel()
        .evaluate("JSON.stringify([window.__rustlook.session(), Object.keys(window.__rustlook)])")
        .await?;
    let leaked = format!("{response:?} {visible}");
    ensure!(
        !leaked.contains(SESSION_SECRET) && !leaked.to_lowercase().contains("bearer"),
        "the session of the page leaked: {leaked}"
    );
    step("the session never leaves the page");

    let foreign = Request::get("https://outlook.office.com/owa/service.svc").with_session();
    match page.fetch(&foreign).await {
        Err(BridgeError::Protocol(_)) => step("the session is not lent to another origin"),
        other => bail!("a foreign origin with session gave {other:?}"),
    }
    Ok(())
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

    println!("engine check on {}", site.url());
    let engine = engine::create(config.clone());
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

    // A second run on the same profile, as when the app is started again with a session:
    // nothing on screen.
    let before = profile_report(profile.path());
    let engine = engine::create(config);
    engine
        .start_hidden()
        .await
        .context("the engine did not start again")?;
    let outcome = restart_checks(&*engine, &site).await;
    let stopped = engine.stop().await;
    if outcome.is_err() {
        println!("profile after the first run:\n{before}");
        println!(
            "profile after the second run:\n{}",
            profile_report(profile.path())
        );
    }
    outcome?;
    stopped.context("the engine did not stop the second time")?;
    println!("engine check passed");
    Ok(())
}

/// What the engine left in its profile that decides whether a session comes back: how the
/// last run is recorded to have ended, and whether a cookie file exists. Names and sizes
/// only, for the log of a failed check.
fn profile_report(root: &std::path::Path) -> String {
    fn walk(folder: &std::path::Path, depth: usize, lines: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, lines);
                }
            } else if name == "Preferences" {
                let exit_type = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .and_then(|value| value.pointer("/profile/exit_type").cloned());
                lines.push(format!("  {}: exit_type {exit_type:?}", path.display()));
            } else if name == "Cookies" {
                let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
                lines.push(format!("  {}: {size} bytes", path.display()));
            }
        }
    }
    let mut lines = Vec::new();
    walk(root, 0, &mut lines);
    lines.sort();
    if lines.is_empty() {
        "  nothing found".to_owned()
    } else {
        lines.join("\n")
    }
}

/// Opens the page of the test site, waiting for the engine to get there.
async fn open_site_page(engine: &dyn engine::Engine, site: &TestSite) -> anyhow::Result<Page> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (channel, _) = engine.open_page(false).await?;
        let page = Page::attach(channel).await?;
        if page.url().await?.starts_with(&site.url()) {
            return Ok(page);
        }
        ensure!(
            tokio::time::Instant::now() < deadline,
            "the page never reached {}",
            site.url()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Whether the session cookie is still there after `what`, on the engines that keep it.
async fn session_kept(engine: &dyn engine::Engine, page: &Page, what: &str) -> anyhow::Result<()> {
    let response = page.fetch(&Request::get("/has-session")).await?;
    let kept = response.body == json!({"session": true});
    if engine.keeps_session_cookies() || kept {
        ensure!(
            kept,
            "the session cookie did not survive {what}: {}",
            response.body
        );
        step(&format!("the session survives {what}"));
    }
    Ok(())
}

/// The sign-in of many organizations lives in session cookies: they must survive a restart,
/// on the engines that can keep them.
async fn restart_checks(engine: &dyn engine::Engine, site: &TestSite) -> anyhow::Result<()> {
    let page = open_site_page(engine, site).await?;
    step("the engine starts again on the same profile, hidden");
    let response = page.fetch(&Request::get("/has-session")).await?;
    let kept = response.body == json!({"session": true});
    if engine.keeps_session_cookies() {
        ensure!(
            kept,
            "the session cookie did not survive the restart: {}",
            response.body
        );
        step("the session survives a restart of the engine");
    } else if kept {
        // Good news that the code does not know yet: say it loudly.
        bail!("this engine kept the session cookie, but says it does not");
    } else {
        println!(
            "  --  this engine drops session cookies at exit: a sign-in that may not persist \
             is asked again at each start (the Chromium engine keeps it)"
        );
    }
    Ok(())
}

async fn checks(
    engine: &dyn engine::Engine,
    site: &TestSite,
    linger: Duration,
) -> anyhow::Result<()> {
    ensure!(engine.is_running().await, "the engine does not answer");

    let page = open_site_page(engine, site).await?;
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

    session_checks(&page).await?;

    let response = page.fetch(&Request::get("/set-session")).await?;
    ensure!(
        response.status == 200,
        "/set-session answered {}",
        response.status
    );
    let response = page.fetch(&Request::get("/has-session")).await?;
    ensure!(
        response.body == json!({"session": true}),
        "the session cookie was not kept: {}",
        response.body
    );

    // Hiding may start the engine again without window (Chromium runs headless): the page
    // is then a new one, and the session must have come along.
    drop(page);
    engine.hide().await.context("hide")?;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let page = open_site_page(engine, site).await?;
    let response = page.fetch(&Request::get("/json")).await?;
    ensure!(
        response.status == 200,
        "the hidden page answered {}",
        response.status
    );
    step("the hidden page keeps answering");
    session_kept(engine, &page, "hiding the window").await?;
    let agent = page.channel().evaluate("navigator.userAgent").await?;
    ensure!(
        !agent.to_string().contains("Headless"),
        "the hidden engine calls itself headless: {agent}"
    );
    step("the hidden engine says it is a normal browser");

    drop(page);
    engine.show().await.context("show")?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let page = open_site_page(engine, site).await?;
    let response = page.fetch(&Request::get("/json")).await?;
    ensure!(
        response.status == 200,
        "the shown page answered {}",
        response.status
    );
    step("the window comes back");
    session_kept(engine, &page, "showing the window").await?;

    if !linger.is_zero() {
        println!("  ..  window stays open for {linger:?}");
        tokio::time::sleep(linger).await;
    }
    Ok(())
}

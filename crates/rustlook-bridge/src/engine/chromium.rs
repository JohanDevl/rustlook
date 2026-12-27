//! An installed Chromium browser as the web engine (Linux and macOS).
//!
//! The browser runs with Rustlook's own profile and `--remote-debugging-port=0`: Chromium
//! picks a free port on `127.0.0.1` and writes it to `DevToolsActivePort` in the profile.
//! The browser runs headless, without window or Dock icon, whenever a session is there. For
//! a sign-in it is started again with a normal, visible window, so that every sign-in flow
//! works, and headless again once the session is there. Each restart keeps the session (see
//! `session_restore`).

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::cdp::CdpChannel;
use crate::engine::locate::find_installed_browser;
use crate::engine::session_restore::keep_session;
use crate::engine::{BoxFuture, Engine, OpenedPage, delete_profile};
use crate::error::BridgeError;

const PORT_FILE: &str = "DevToolsActivePort";
/// Held, with a file lock, by the one process that drives the browser of this profile.
const LOCK_FILE: &str = "rustlook-engine.lock";
/// How long a fresh browser may take to open its debugging port.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How many times a browser that crashes or hangs on its way up is started. Chromium does,
/// now and then, most of all right after another one quit on the same profile.
const START_ATTEMPTS: u32 = 2;
const START_POLL: Duration = Duration::from_millis(100);
/// How long the browser gets to quit by itself before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// How to start the browser.
#[derive(Debug, Clone)]
pub struct ChromiumConfig {
    /// The browser executable. `None` searches for Chrome, Edge, Chromium, then Brave.
    pub executable: Option<PathBuf>,
    /// Rustlook's own profile folder. Never the user's everyday profile.
    pub profile_dir: PathBuf,
    /// The page the window opens on.
    pub start_url: String,
    pub window_size: (u32, u32),
    /// Extra command-line switches, for development.
    pub extra_arguments: Vec<String>,
}

impl ChromiumConfig {
    pub fn new(profile_dir: impl Into<PathBuf>, start_url: impl Into<String>) -> Self {
        ChromiumConfig {
            executable: None,
            profile_dir: profile_dir.into(),
            start_url: start_url.into(),
            window_size: (1100, 800),
            extra_arguments: Vec::new(),
        }
    }
}

/// How the browser runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// A normal window, for the sign-in.
    Visible,
    /// No window and no Dock icon. The browser says it is the Chrome it is, with this user
    /// agent: headless Chromium otherwise calls itself `HeadlessChrome`.
    Headless { user_agent: String },
}

/// The user agent of a normal Chrome of this major version on this OS.
pub fn user_agent(major: u32) -> String {
    let system = if cfg!(target_os = "macos") {
        "Macintosh; Intel Mac OS X 10_15_7"
    } else if cfg!(windows) {
        "Windows NT 10.0; Win64; x64"
    } else {
        "X11; Linux x86_64"
    };
    format!(
        "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    )
}

/// The highest major version in the output of `--version`, e.g. `Google Chrome 143.0.7499.40`.
/// Forks print their own version first, as in "Helium 0.21.3.1 (Chromium 143.0.7499.40)".
pub fn major_version(output: &str) -> Option<u32> {
    output
        .split(|character: char| character.is_whitespace() || character == '(' || character == ')')
        .filter(|word| word.contains('.'))
        .filter_map(|word| word.split('.').next()?.parse::<u32>().ok())
        .max()
}

/// When `--version` says nothing: a recent major, so the user agent still looks current.
const FALLBACK_MAJOR: u32 = 143;

/// The command line of the browser.
pub fn arguments(config: &ChromiumConfig, mode: &Mode) -> Vec<String> {
    let mut arguments = vec![
        // Port 0: Chromium picks a free port, bound to 127.0.0.1 only.
        "--remote-debugging-port=0".to_owned(),
        format!("--user-data-dir={}", config.profile_dir.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        format!(
            "--window-size={},{}",
            config.window_size.0, config.window_size.1
        ),
        // The page is the backend: it must keep answering while its window is minimized.
        "--disable-background-timer-throttling".to_owned(),
        "--disable-renderer-backgrounding".to_owned(),
        "--disable-backgrounding-occluded-windows".to_owned(),
        // The last run is marked as crashed so that the session cookies come back (see
        // `session_restore`); Chromium must not offer to restore pages because of it.
        "--hide-crash-restore-bubble".to_owned(),
    ];
    match mode {
        Mode::Visible => arguments.push(format!("--app={}", config.start_url)),
        Mode::Headless { user_agent } => arguments.extend([
            "--headless=new".to_owned(),
            format!("--user-agent={user_agent}"),
            config.start_url.clone(),
        ]),
    }
    arguments.extend(config.extra_arguments.iter().cloned());
    arguments
}

/// Where the DevTools of a running browser listen, as written in `DevToolsActivePort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevToolsEndpoint {
    pub port: u16,
    /// The path of the browser target, e.g. `/devtools/browser/<id>`.
    pub browser_path: String,
}

impl DevToolsEndpoint {
    /// Parses the two lines of `DevToolsActivePort`: the port, then the browser path.
    pub fn parse(content: &str) -> Option<DevToolsEndpoint> {
        let mut lines = content.lines();
        let port = lines
            .next()?
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)?;
        let browser_path = lines.next()?.trim();
        browser_path
            .starts_with("/devtools/browser/")
            .then(|| DevToolsEndpoint {
                port,
                browser_path: browser_path.to_owned(),
            })
    }

    fn read(profile_dir: &Path) -> Option<DevToolsEndpoint> {
        DevToolsEndpoint::parse(&std::fs::read_to_string(profile_dir.join(PORT_FILE)).ok()?)
    }

    /// Always the loopback address: the port is never reachable from another machine.
    pub fn browser_url(&self) -> String {
        format!("ws://127.0.0.1:{}{}", self.port, self.browser_path)
    }

    pub fn page_url(&self, target_id: &str) -> String {
        format!("ws://127.0.0.1:{}/devtools/page/{target_id}", self.port)
    }
}

struct Running {
    /// Keeps the profile to this process until the engine stops.
    _lock: std::fs::File,
    /// `None` for a browser a previous run left behind.
    child: Option<Child>,
    endpoint: DevToolsEndpoint,
    browser: CdpChannel,
}

/// A Chromium browser started and stopped by Rustlook.
pub struct ChromiumEngine {
    config: ChromiumConfig,
    running: Mutex<Option<Running>>,
    start_timeout: Duration,
    /// Whether the next start, and the browser running now, are headless.
    headless: AtomicBool,
    /// The user agent of the installed browser, worked out once.
    user_agent: OnceLock<String>,
}

impl ChromiumEngine {
    pub fn new(config: ChromiumConfig) -> Self {
        ChromiumEngine {
            config,
            running: Mutex::new(None),
            start_timeout: START_TIMEOUT,
            headless: AtomicBool::new(false),
            user_agent: OnceLock::new(),
        }
    }

    fn mode(&self, executable: &Path) -> Mode {
        if !self.headless.load(Ordering::SeqCst) {
            return Mode::Visible;
        }
        let user_agent = self.user_agent.get_or_init(|| {
            let major = std::process::Command::new(executable)
                .arg("--version")
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .and_then(|output| major_version(&String::from_utf8_lossy(&output.stdout)))
                .unwrap_or(FALLBACK_MAJOR);
            user_agent(major)
        });
        Mode::Headless {
            user_agent: user_agent.clone(),
        }
    }

    /// Starts the browser again in the other mode, when it runs in the wrong one. A clean
    /// quit writes the session to the profile, and the next start reads it back.
    async fn switch_mode(&self, headless: bool) -> Result<(), BridgeError> {
        let was = self.headless.swap(headless, Ordering::SeqCst);
        if was == headless || !self.is_running().await {
            return Ok(());
        }
        tracing::info!(headless, "starting the browser again");
        self.stop().await?;
        self.start().await
    }

    pub fn config(&self) -> &ChromiumConfig {
        &self.config
    }

    /// The debugging port, once the browser runs.
    pub async fn port(&self) -> Option<u16> {
        self.running
            .lock()
            .await
            .as_ref()
            .map(|running| running.endpoint.port)
    }

    async fn start_locked(&self, slot: &mut Option<Running>) -> Result<(), BridgeError> {
        if let Some(running) = slot.as_mut() {
            let exited = match running.child.as_mut() {
                Some(child) => !matches!(child.try_wait(), Ok(None)),
                None => false,
            };
            if !exited && !running.browser.is_closed() {
                return Ok(());
            }
            *slot = None;
        }
        let profile_dir = &self.config.profile_dir;
        create_private_dir(profile_dir).map_err(|error| {
            BridgeError::NoEngine(format!(
                "cannot create the browser profile {}: {error}",
                profile_dir.display()
            ))
        })?;
        // One process per profile: a second one would take over the browser of the first and
        // close it on exit. The lock goes away with its process, even after a crash.
        let lock = lock_profile(profile_dir)?;
        // A crashed run may have left its browser behind. A second browser on the same profile
        // would only hand over to the first and exit, so take the first one over.
        if let Some(endpoint) = DevToolsEndpoint::read(profile_dir)
            && let Ok((browser, _)) = CdpChannel::connect(&endpoint.browser_url(), false).await
        {
            tracing::info!(
                port = endpoint.port,
                "took over the browser of a previous run"
            );
            *slot = Some(Running {
                _lock: lock,
                child: None,
                endpoint,
                browser,
            });
            return Ok(());
        }
        let executable = find_installed_browser(self.config.executable.as_deref())?;
        let mode = self.mode(&executable);
        let mut attempt = 1;
        let (child, endpoint, browser) = loop {
            let mut child = self.spawn(&executable, &mode)?;
            match wait_for_devtools(profile_dir, &mut child, self.start_timeout).await {
                Ok((endpoint, browser)) => break (child, endpoint, browser),
                Err(failure) => {
                    // Nothing of this browser may be left on the profile for the next one.
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    if attempt == START_ATTEMPTS || !failure.may_pass() {
                        return Err(BridgeError::NoEngine(failure.to_string()));
                    }
                    tracing::warn!(%failure, "starting the browser once more");
                    attempt += 1;
                }
            }
        };
        tracing::info!(
            browser = %executable.display(),
            port = endpoint.port,
            headless = matches!(mode, Mode::Headless { .. }),
            "browser started"
        );
        *slot = Some(Running {
            _lock: lock,
            child: Some(child),
            endpoint,
            browser,
        });
        Ok(())
    }

    /// Starts the browser process on the profile, without waiting for it to answer.
    fn spawn(&self, executable: &Path, mode: &Mode) -> Result<Child, BridgeError> {
        let profile_dir = &self.config.profile_dir;
        let _ = std::fs::remove_file(profile_dir.join(PORT_FILE));
        if let Err(error) = keep_session(&profile_dir.join("Default").join("Preferences")) {
            tracing::warn!(%error, "the session may not survive this restart");
        }
        Command::new(executable)
            .args(arguments(&self.config, mode))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Whatever happens to Rustlook, the browser and its port do not outlive it.
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                BridgeError::NoEngine(format!("cannot start {}: {error}", executable.display()))
            })
    }

    async fn browser(&self) -> Result<(CdpChannel, DevToolsEndpoint), BridgeError> {
        let mut slot = self.running.lock().await;
        self.start_locked(&mut slot).await?;
        let running = slot.as_ref().expect("started above");
        Ok((running.browser.clone(), running.endpoint.clone()))
    }

    /// The page target that holds Outlook Web, opening a new window when the user closed it.
    async fn page_target(&self, browser: &CdpChannel) -> Result<String, BridgeError> {
        let targets = browser.call("Target.getTargets", json!({})).await?;
        if let Some(target_id) = first_page_target(&targets) {
            return Ok(target_id);
        }
        let created = browser
            .call(
                "Target.createTarget",
                json!({"url": self.config.start_url, "newWindow": true}),
            )
            .await?;
        created
            .get("targetId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| BridgeError::protocol("the browser opened no page"))
    }

    async fn set_window_state(&self, state: &str) -> Result<(), BridgeError> {
        let (browser, _) = self.browser().await?;
        let target_id = self.page_target(&browser).await?;
        let window = browser
            .call("Browser.getWindowForTarget", json!({"targetId": target_id}))
            .await?;
        let window_id = window
            .get("windowId")
            .and_then(Value::as_i64)
            .ok_or_else(|| BridgeError::protocol("the page has no window"))?;
        browser
            .call(
                "Browser.setWindowBounds",
                json!({"windowId": window_id, "bounds": {"windowState": state}}),
            )
            .await?;
        if state == "normal" {
            browser
                .call("Target.activateTarget", json!({"targetId": target_id}))
                .await?;
        }
        Ok(())
    }
}

/// The first real page among the targets: not DevTools, an extension or an internal page.
fn first_page_target(targets: &Value) -> Option<String> {
    targets
        .get("targetInfos")?
        .as_array()?
        .iter()
        .find(|target| {
            let url = target
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            target.get("type").and_then(Value::as_str) == Some("page")
                && !["devtools://", "chrome-extension://", "chrome://", "edge://"]
                    .iter()
                    .any(|internal| url.starts_with(internal))
        })?
        .get("targetId")?
        .as_str()
        .map(str::to_owned)
}

/// Why a browser that was started cannot be used.
#[derive(Debug, thiserror::Error)]
enum StartFailure {
    #[error("the browser exited right after it started ({0})")]
    Exited(ExitStatus),
    #[error("the browser opened no debugging port within {0:?}")]
    NoPort(Duration),
}

impl StartFailure {
    /// Whether another start may go better. A browser that quits without an error did what it
    /// was asked: it handed over to another one that has the profile, and would do it again.
    fn may_pass(&self) -> bool {
        match self {
            StartFailure::Exited(status) => !status.success(),
            StartFailure::NoPort(_) => true,
        }
    }
}

async fn wait_for_devtools(
    profile_dir: &Path,
    child: &mut Child,
    timeout: Duration,
) -> Result<(DevToolsEndpoint, CdpChannel), StartFailure> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(endpoint) = DevToolsEndpoint::read(profile_dir)
            && let Ok((browser, _)) = CdpChannel::connect(&endpoint.browser_url(), false).await
        {
            return Ok((endpoint, browser));
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(StartFailure::Exited(status));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(StartFailure::NoPort(timeout));
        }
        tokio::time::sleep(START_POLL).await;
    }
}

/// Takes the profile for this process, or says that another Rustlook already has it.
fn lock_profile(profile_dir: &Path) -> Result<std::fs::File, BridgeError> {
    let path = profile_dir.join(LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|error| {
            BridgeError::NoEngine(format!("cannot open {}: {error}", path.display()))
        })?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(BridgeError::NoEngine(
            "another Rustlook is already using this browser profile; close it first".into(),
        )),
        Err(std::fs::TryLockError::Error(error)) => Err(BridgeError::NoEngine(format!(
            "cannot lock {}: {error}",
            path.display()
        ))),
    }
}

/// The profile holds the Microsoft session: on Unix only the user may enter it.
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

impl Engine for ChromiumEngine {
    fn start(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            let mut slot = self.running.lock().await;
            self.start_locked(&mut slot).await
        })
    }

    fn open_page(&self, with_events: bool) -> BoxFuture<'_, Result<OpenedPage, BridgeError>> {
        Box::pin(async move {
            let (browser, endpoint) = self.browser().await?;
            let target_id = self.page_target(&browser).await?;
            CdpChannel::connect(&endpoint.page_url(&target_id), with_events).await
        })
    }

    fn start_hidden(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            self.headless.store(true, Ordering::SeqCst);
            self.start().await
        })
    }

    fn show(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            self.switch_mode(false).await?;
            self.set_window_state("normal").await
        })
    }

    fn hide(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(self.switch_mode(true))
    }

    fn is_shown(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            // Asks the browser that runs, and never starts one: that would open the window
            // the user just closed. On macOS the browser outlives its last window.
            let browser = match self.running.lock().await.as_ref() {
                Some(running) => running.browser.clone(),
                None => return false,
            };
            browser
                .call("Target.getTargets", json!({}))
                .await
                .is_ok_and(|targets| first_page_target(&targets).is_some())
        })
    }

    fn is_running(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let mut slot = self.running.lock().await;
            let Some(running) = slot.as_mut() else {
                return false;
            };
            let exited = match running.child.as_mut() {
                Some(child) => !matches!(child.try_wait(), Ok(None)),
                None => false,
            };
            !exited
                && running
                    .browser
                    .call("Browser.getVersion", json!({}))
                    .await
                    .is_ok()
        })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            let Some(mut running) = self.running.lock().await.take() else {
                return Ok(());
            };
            // A clean quit lets the browser write its cookies, which hold the session.
            let asked = running.browser.call("Browser.close", json!({})).await;
            if let Some(child) = running.child.as_mut() {
                let quit = tokio::time::timeout(STOP_GRACE, child.wait()).await;
                if quit.is_err() {
                    tracing::warn!("the browser did not quit in time, killing it");
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
            } else if let Err(error) = asked {
                tracing::warn!(%error, "could not ask the adopted browser to quit");
            }
            let _ = std::fs::remove_file(self.config.profile_dir.join(PORT_FILE));
            Ok(())
        })
    }

    fn forget(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            self.stop().await?;
            delete_profile(&self.config.profile_dir).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ChromiumConfig {
        ChromiumConfig::new(
            "/data/Rustlook/browser-profile",
            "https://outlook.office.com/mail/",
        )
    }

    fn headless() -> Mode {
        Mode::Headless {
            user_agent: user_agent(143),
        }
    }

    #[test]
    fn the_command_line_isolates_the_profile_and_opens_a_local_random_port() {
        let arguments = arguments(&config(), &Mode::Visible);
        assert_eq!(
            &arguments[..4],
            [
                "--remote-debugging-port=0",
                "--user-data-dir=/data/Rustlook/browser-profile",
                "--no-first-run",
                "--no-default-browser-check",
            ]
        );
        assert!(arguments.contains(&"--app=https://outlook.office.com/mail/".to_owned()));
    }

    #[test]
    fn the_sign_in_is_never_headless_and_the_port_never_leaves_the_machine() {
        for mode in [Mode::Visible, headless()] {
            let arguments = arguments(&config(), &mode);
            for argument in &arguments {
                if mode == Mode::Visible {
                    assert!(!argument.contains("headless"), "{argument}");
                    assert!(!argument.contains("user-agent"), "{argument}");
                }
                assert!(!argument.contains("remote-debugging-address"), "{argument}");
                assert!(!argument.contains("remote-allow-origins"), "{argument}");
            }
        }
    }

    #[test]
    fn headless_says_it_is_a_normal_chrome_and_opens_the_start_page() {
        let arguments = arguments(&config(), &headless());
        assert!(arguments.contains(&"--headless=new".to_owned()));
        let agent = arguments
            .iter()
            .find_map(|argument| argument.strip_prefix("--user-agent="))
            .unwrap();
        assert!(
            agent.contains("Chrome/143.0.0.0") && !agent.contains("Headless"),
            "{agent}"
        );
        assert!(arguments.contains(&"https://outlook.office.com/mail/".to_owned()));
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.starts_with("--app="))
        );
    }

    #[test]
    fn the_major_version_is_read_from_any_browser() {
        assert_eq!(major_version("Google Chrome 143.0.7499.40 \n"), Some(143));
        assert_eq!(
            major_version("Helium 0.21.3.1 (Chromium 157.0.8103.78)"),
            Some(157)
        );
        assert_eq!(major_version("Microsoft Edge 142.0.3595.53"), Some(142));
        assert_eq!(major_version("nothing here"), None);
    }

    #[test]
    fn extra_arguments_come_last() {
        let mut config = config();
        config.extra_arguments = vec!["--lang=fr".to_owned()];
        for mode in [Mode::Visible, headless()] {
            assert_eq!(
                arguments(&config, &mode).last().map(String::as_str),
                Some("--lang=fr")
            );
        }
    }

    #[test]
    fn the_port_file_gives_port_and_browser_path() {
        let endpoint =
            DevToolsEndpoint::parse("52590\n/devtools/browser/d163cfbd-8919-4ec2\n").unwrap();
        assert_eq!(endpoint.port, 52590);
        assert_eq!(
            endpoint.browser_url(),
            "ws://127.0.0.1:52590/devtools/browser/d163cfbd-8919-4ec2"
        );
        assert_eq!(
            endpoint.page_url("ABC"),
            "ws://127.0.0.1:52590/devtools/page/ABC"
        );
    }

    #[test]
    fn a_half_written_or_foreign_port_file_is_ignored() {
        for content in [
            "",
            "52590",
            "52590\n",
            "0\n/devtools/browser/x",
            "abc\n/devtools/browser/x",
            "52590\nhttp://evil.example/",
        ] {
            assert_eq!(DevToolsEndpoint::parse(content), None, "{content:?}");
        }
    }

    #[test]
    fn a_profile_is_driven_by_one_engine_at_a_time() {
        let directory = tempfile::tempdir().unwrap();
        let first = lock_profile(directory.path()).unwrap();
        let error = lock_profile(directory.path()).unwrap_err();
        assert!(
            matches!(&error, BridgeError::NoEngine(text) if text.contains("already using")),
            "{error}"
        );
        drop(first);
        lock_profile(directory.path()).unwrap();
    }

    #[test]
    fn internal_pages_are_not_the_outlook_page() {
        let targets = json!({"targetInfos": [
            {"targetId": "W", "type": "service_worker", "url": "https://outlook.office.com/sw.js"},
            {"targetId": "D", "type": "page", "url": "devtools://devtools/bundled/inspector.html"},
            {"targetId": "P", "type": "page", "url": "https://login.microsoftonline.com/common/oauth2/authorize"},
        ]});
        assert_eq!(first_page_target(&targets).as_deref(), Some("P"));
        assert_eq!(first_page_target(&json!({"targetInfos": []})), None);
    }

    /// An engine whose browser is a script, the first `failures` starts of which fail the
    /// way `failure` says.
    #[cfg(unix)]
    async fn fake_engine(failures: u32, failure: &str) -> (ChromiumEngine, tempfile::TempDir) {
        let devtools = crate::cdp::test_support::serve(|_, _| Ok(json!({}))).await;
        let port = devtools.rsplit(':').next().unwrap();
        let profile = tempfile::tempdir().unwrap();
        for (name, content) in [
            ("failures", failures.to_string().as_str()),
            ("failure", failure),
            ("port", port),
        ] {
            std::fs::write(profile.path().join(name), content).unwrap();
        }
        let mut config = ChromiumConfig::new(profile.path(), "about:blank");
        config.executable =
            Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-browser.sh"));
        (ChromiumEngine::new(config), profile)
    }

    #[cfg(unix)]
    fn starts(profile: &tempfile::TempDir) -> usize {
        std::fs::read_to_string(profile.path().join("starts"))
            .unwrap()
            .lines()
            .count()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_browser_that_crashes_or_hangs_once_is_started_again() {
        for failure in ["crash", "hang"] {
            let (mut engine, profile) = fake_engine(1, failure).await;
            if failure == "hang" {
                engine.start_timeout = Duration::from_secs(2);
            }
            engine.start().await.unwrap();
            assert_eq!(starts(&profile), 2, "{failure}");
            assert!(engine.port().await.is_some());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_browser_that_keeps_crashing_is_given_up() {
        let (engine, profile) = fake_engine(9, "crash").await;
        let error = engine.start().await.unwrap_err().to_string();
        assert!(error.contains("exited right after it started"), "{error}");
        assert_eq!(starts(&profile), START_ATTEMPTS as usize);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_browser_that_hands_over_to_another_one_is_not_started_again() {
        let (engine, profile) = fake_engine(9, "hand-over").await;
        assert!(engine.start().await.is_err());
        assert_eq!(starts(&profile), 1);
    }
}

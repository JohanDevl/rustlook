//! Updates of Rustlook in the window: looking for a newer build, installing it when the
//! user says so, starting again on it. The rules and the installation are in
//! [`rustlook_core::update`].
//!
//! The requests go to GitHub, not to the mailbox. They say nothing about the user or the
//! version that runs, and none is made by a build that did not come from the project's
//! releases, nor by the demo mailbox.

use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, EventEmitter, Task};
use rustlook_core::config::{self, UpdateChannel};
use rustlook_core::paths::HOME_VARIABLE;
use rustlook_core::update::{
    self, Asset, Build, Offer, Package, Release, Staging, UpdateError, display_name,
};
use tokio::sync::mpsc;

use crate::pictures::USER_AGENT;
use crate::state::{EngineRuntime, runtime};

const API: &str = "https://api.github.com/repos/JohanDevl/rustlook";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Where the builds come from. Both calls block.
pub trait Source: Send + Sync + 'static {
    fn releases(&self, channel: UpdateChannel) -> anyhow::Result<Vec<Release>>;

    /// Writes a file of a release to `path`, telling how many bytes are there.
    fn download(
        &self,
        asset: &Asset,
        path: &Path,
        progress: &mut dyn FnMut(u64),
    ) -> anyhow::Result<()>;
}

/// The releases of the project on GitHub.
pub struct GitHub {
    agent: ureq::Agent,
    api: String,
}

impl GitHub {
    pub fn new() -> Self {
        GitHub::at(API, true)
    }

    fn at(api: &str, https_only: bool) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(https_only)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(CONNECT_TIMEOUT))
            .timeout_recv_body(Some(DOWNLOAD_TIMEOUT))
            .user_agent(USER_AGENT)
            .build()
            .into();
        GitHub {
            agent,
            api: api.to_owned(),
        }
    }
}

impl Default for GitHub {
    fn default() -> Self {
        GitHub::new()
    }
}

impl Source for GitHub {
    fn releases(&self, channel: UpdateChannel) -> anyhow::Result<Vec<Release>> {
        let url = format!("{}/{}", self.api, update::releases_query(channel));
        let answer = self
            .agent
            .get(url)
            .header("accept", "application/vnd.github+json")
            .call()?
            .body_mut()
            .read_to_string()?;
        Ok(update::parse_releases(&answer)?)
    }

    fn download(
        &self,
        asset: &Asset,
        path: &Path,
        progress: &mut dyn FnMut(u64),
    ) -> anyhow::Result<()> {
        let mut answer = self.agent.get(&asset.url).call()?;
        // Never more than announced: the checksum would refuse it anyway.
        let mut reader = answer
            .body_mut()
            .with_config()
            .limit(asset.size + 1)
            .reader();
        let mut file = std::fs::File::create(path)?;
        let mut buffer = vec![0; 64 * 1024];
        let mut received = 0;
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
            received += read as u64;
            progress(received);
        }
        file.sync_all()?;
        Ok(())
    }
}

/// Where the update stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing was asked yet.
    Unknown,
    Checking,
    UpToDate,
    Available(Offer),
    Downloading {
        offer: Offer,
        percent: u8,
    },
    Installing(Offer),
    /// The new version is in place: the next start is on it.
    Installed(Offer),
    Failed {
        reason: String,
        /// The update that could not be installed. `None` when looking for one failed.
        offer: Option<Offer>,
    },
}

/// Something to tell the user, who may be looking elsewhere: see
/// [`Updates::take_announcement`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Announcement;

/// What the installation tells while it runs.
enum Step {
    Percent(u8),
    Installing,
}

pub struct Updates {
    build: Build,
    package: Package,
    source: Arc<dyn Source>,
    runtime: EngineRuntime,
    channel: UpdateChannel,
    automatic: bool,
    status: Status,
    /// The last build announced: each is announced once.
    announced: Option<String>,
    /// Whether something is still to tell: no window may be open yet.
    to_tell: bool,
    /// The check or the installation in progress. Dropping a check forgets its answer.
    work: Option<Task<()>>,
    timer: Option<Task<()>>,
}

impl EventEmitter<Announcement> for Updates {}

impl Updates {
    pub fn new(
        build: Build,
        package: Package,
        source: Arc<dyn Source>,
        runtime: EngineRuntime,
        settings: &config::Updates,
    ) -> Self {
        Updates {
            build,
            package,
            source,
            runtime,
            channel: settings.channel,
            automatic: settings.check,
            status: Status::Unknown,
            announced: None,
            to_tell: false,
            work: None,
            timer: None,
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The version that runs, as shown to the user.
    pub fn running(&self) -> &str {
        display_name(&self.build.tag)
    }

    fn announce(&mut self, cx: &mut Context<Self>) {
        self.to_tell = true;
        cx.emit(Announcement);
    }

    /// What is to tell the user, once.
    pub fn take_announcement(&mut self) -> Option<Status> {
        std::mem::take(&mut self.to_tell).then(|| self.status.clone())
    }

    /// Whether an update is on its way or in place: nothing else can start.
    fn is_underway(&self) -> bool {
        matches!(
            self.status,
            Status::Downloading { .. } | Status::Installing(_) | Status::Installed(_)
        )
    }

    /// Runs work that blocks off the UI thread. `None` when it panicked.
    fn blocking<T: Send + 'static>(
        &self,
        cx: &Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Task<Option<T>> {
        match self.runtime {
            EngineRuntime::Gpui => cx.background_spawn(async move { Some(work()) }),
            EngineRuntime::Tokio => {
                let handle = runtime().spawn_blocking(work);
                cx.background_spawn(async move { handle.await.ok() })
            }
        }
    }

    /// Looks for updates now and from time to time, as long as the settings allow it.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        let package = self.package.clone();
        let cleaned = self.blocking(cx, move || package.clean());
        self.timer = Some(cx.spawn(async move |this, cx| {
            cleaned.await;
            loop {
                let alive = this.update(cx, |this, cx| {
                    if this.automatic {
                        this.look(false, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        }));
    }

    pub fn set_automatic(&mut self, automatic: bool) {
        self.automatic = automatic;
    }

    /// Follows another channel, and looks at once at what it has.
    pub fn set_channel(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        if self.channel != channel {
            self.channel = channel;
            self.check(cx);
        }
    }

    /// Looks for an update because the user asked: the outcome is announced, whatever it is.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        self.look(true, cx);
    }

    fn look(&mut self, asked: bool, cx: &mut Context<Self>) {
        if self.is_underway() || (!asked && self.status == Status::Checking) {
            return;
        }
        if asked {
            self.status = Status::Checking;
            cx.notify();
        }
        let (source, channel) = (self.source.clone(), self.channel);
        let (build, package) = (self.build.clone(), self.package.clone());
        let search = self.blocking(cx, move || {
            let releases = source.releases(channel)?;
            let mut offer = update::newest(&releases, channel, &build, &package);
            if let Some(offer) = &mut offer
                && offer.file.is_some()
                && !package.can_be_replaced()
            {
                offer.file = None;
            }
            anyhow::Ok(offer)
        });
        self.work = Some(cx.spawn(async move |this, cx| {
            let outcome = search
                .await
                .unwrap_or_else(|| Err(anyhow::anyhow!("the search stopped unexpectedly")));
            _ = this.update(cx, |this, cx| this.looked(asked, outcome, cx));
        }));
    }

    fn looked(
        &mut self,
        asked: bool,
        outcome: anyhow::Result<Option<Offer>>,
        cx: &mut Context<Self>,
    ) {
        let mut announce = asked;
        match outcome {
            Ok(Some(offer)) => {
                announce |= self.announced.as_ref() != Some(&offer.tag);
                self.announced = Some(offer.tag.clone());
                self.status = Status::Available(offer);
            }
            Ok(None) => self.status = Status::UpToDate,
            Err(error) => {
                tracing::warn!(%error, "could not look for updates");
                // Without a network, a check nobody asked for is nobody's concern.
                if asked {
                    self.status = Status::Failed {
                        reason: error.to_string(),
                        offer: None,
                    };
                }
            }
        }
        if announce {
            self.announce(cx);
        }
        cx.notify();
    }

    /// Downloads the update found, checks it and puts it in place. Nothing happens when
    /// there is none, or when the user has to install it.
    pub fn install(&mut self, cx: &mut Context<Self>) {
        let Status::Available(offer) = &self.status else {
            return;
        };
        let offer = offer.clone();
        let Some(asset) = offer.file.clone() else {
            return;
        };
        self.status = Status::Downloading {
            offer: offer.clone(),
            percent: 0,
        };
        cx.notify();
        let (source, package) = (self.source.clone(), self.package.clone());
        let (tell, mut steps) = mpsc::unbounded_channel();
        let installation = self.blocking(cx, move || {
            let staging = Staging::create(&package)?;
            let mut last = 0;
            source.download(&asset, &staging.file(&asset), &mut |received| {
                let percent = (received * 100 / asset.size.max(1)).min(100) as u8;
                if percent != last {
                    last = percent;
                    _ = tell.send(Step::Percent(percent));
                }
            })?;
            _ = tell.send(Step::Installing);
            update::install(&package, &asset, staging)?;
            anyhow::Ok(())
        });
        self.work = Some(cx.spawn(async move |this, cx| {
            // Ends with the installation, which holds the other end.
            while let Some(step) = steps.recv().await {
                _ = this.update(cx, |this, cx| {
                    let offer = offer.clone();
                    this.status = match step {
                        Step::Percent(percent) => Status::Downloading { offer, percent },
                        Step::Installing => Status::Installing(offer),
                    };
                    cx.notify();
                });
            }
            let outcome = installation
                .await
                .unwrap_or_else(|| Err(anyhow::anyhow!("the update stopped unexpectedly")));
            _ = this.update(cx, |this, cx| this.installed(offer, outcome, cx));
        }));
    }

    fn installed(&mut self, offer: Offer, outcome: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.status = match outcome {
            Ok(()) => {
                tracing::info!(version = offer.name(), "update installed");
                Status::Installed(offer)
            }
            // The user changed their mind: the offer stands.
            Err(error) if matches!(error.downcast_ref(), Some(UpdateError::Declined)) => {
                Status::Available(offer)
            }
            Err(error) => {
                tracing::warn!(%error, "the update could not be installed");
                Status::Failed {
                    reason: error.to_string(),
                    offer: Some(offer),
                }
            }
        };
        if !matches!(self.status, Status::Available(_)) {
            self.announce(cx);
        }
        cx.notify();
    }

    /// Quits, then starts the new version once this one is gone: they share the browser
    /// profile and the cache.
    pub fn restart(&self, cx: &mut App) {
        let Some(program) = self.package.program() else {
            return;
        };
        if !cfg!(target_os = "macos") {
            cx.set_restart_path(program.to_path_buf());
            cx.restart();
            return;
        }
        // GPUI does the same on macOS, but its `open` starts the app without the
        // environment: a nightly kept in a folder of its own would use the main cache.
        let home = std::env::var_os(HOME_VARIABLE);
        match reopen(program, std::process::id(), home).spawn() {
            Ok(_) => cx.quit(),
            Err(error) => tracing::error!(%error, "could not start again"),
        }
    }
}

/// Opens an app of macOS once the process `pid` has ended.
fn reopen(bundle: &Path, pid: u32, home: Option<OsString>) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(
            "while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; \
             exec /usr/bin/open -n \"$@\"",
        )
        .arg(pid.to_string());
    if let Some(home) = home {
        let mut variable = OsString::from(HOME_VARIABLE);
        variable.push("=");
        variable.push(home);
        command.arg("--env").arg(variable);
    }
    command.arg(bundle);
    command
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// Answers each request in turn, and gives back what was asked.
    fn server(answers: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let serving = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n") {
                        stream.read_exact(&mut byte).unwrap();
                        request.push(byte[0]);
                    }
                    stream.write_all(&answer).unwrap();
                    String::from_utf8(request).unwrap().to_lowercase()
                })
                .collect()
        });
        (address, serving)
    }

    fn ok(body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[test]
    fn each_channel_asks_for_its_releases_and_says_nothing_of_the_user() {
        let release = r#"{"tag_name":"v0.3.0","html_url":"https://example.com","created_at":"2027-01-01T00:00:00Z"}"#;
        let (address, serving) = server(vec![ok(release), ok(&format!("[{release}]"))]);
        let github = GitHub::at(&format!("{address}/repos/a/b"), false);
        for channel in [UpdateChannel::Stable, UpdateChannel::Nightly] {
            assert_eq!(github.releases(channel).unwrap()[0].tag, "v0.3.0");
        }
        let requests = serving.join().unwrap();
        assert!(requests[0].starts_with("get /repos/a/b/releases/latest http"));
        assert!(requests[1].starts_with("get /repos/a/b/releases?per_page=30 http"));
        for request in requests {
            assert!(request.contains("user-agent: rustlook\r\n"), "{request}");
            assert!(!request.contains("authorization") && !request.contains("cookie"));
        }
    }

    #[test]
    fn a_refusal_of_github_is_an_error() {
        let refusal = b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let (address, serving) = server(vec![refusal.to_vec()]);
        let github = GitHub::at(&address, false);
        assert!(github.releases(UpdateChannel::Stable).is_err());
        serving.join().unwrap();
    }

    #[test]
    fn a_file_is_downloaded_with_its_progress_and_never_beyond_its_size() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        let (address, serving) = server(vec![ok("content"), ok("content and more")]);
        let github = GitHub::at(&address, false);
        let asset = Asset {
            name: "file".into(),
            url: format!("{address}/file"),
            size: 7,
            digest: None,
        };
        let mut received = 0;
        github
            .download(&asset, &path, &mut |bytes| received = bytes)
            .unwrap();
        assert_eq!(received, 7);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "content");
        assert!(github.download(&asset, &path, &mut |_| {}).is_err());
        serving.join().unwrap();
    }

    #[test]
    fn updates_only_come_over_https() {
        let github = GitHub::at("http://127.0.0.1:9", true);
        let error = github.releases(UpdateChannel::Stable).unwrap_err();
        assert!(error.to_string().contains("https"), "{error}");
        assert!(API.starts_with("https://"));
    }

    #[test]
    fn the_app_opens_again_with_the_folder_it_ran_with() {
        let bundle = Path::new("/Applications/Rustlook.app");
        let arguments = |home: Option<&str>| -> Vec<String> {
            reopen(bundle, 42, home.map(OsString::from))
                .get_args()
                .skip(2)
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(arguments(None), ["42", "/Applications/Rustlook.app"]);
        assert_eq!(
            arguments(Some("/tmp/a b")),
            [
                "42",
                "--env",
                "RUSTLOOK_HOME=/tmp/a b",
                "/Applications/Rustlook.app"
            ]
        );
    }
}

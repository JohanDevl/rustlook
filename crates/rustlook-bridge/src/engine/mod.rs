//! The web engine that holds the signed-in Outlook Web page.
//!
//! - Windows: WebView2, driven through its native DevTools API (no port is opened).
//! - Linux and macOS: an installed Chromium browser, started with a profile of its own and a
//!   debugging port on `127.0.0.1`.
//!
//! Everything above this module only sees the [`Engine`] trait and a [`CdpChannel`].

use std::future::Future;
use std::pin::Pin;

use crate::cdp::{CdpChannel, CdpEvents};
use crate::error::BridgeError;

pub mod chromium;
pub mod locate;
pub mod session_restore;
#[cfg(windows)]
pub mod webview2;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Which engine holds the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineKind {
    /// WebView2 on Windows, an installed Chromium browser elsewhere.
    #[default]
    Auto,
    /// An installed Chromium browser, on any OS.
    Chromium,
}

/// What every engine needs to know.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub kind: EngineKind,
    /// Rustlook's own browser profile (or WebView2 user data folder).
    pub profile_dir: PathBuf,
    /// The page the engine opens on.
    pub start_url: String,
    /// The Chromium browser to use instead of searching for one (Linux and macOS).
    pub browser_path: Option<PathBuf>,
    /// Whether WebView2 may sign in by itself with the account of Windows. Not for a second
    /// mailbox: it would always be the one of that account.
    pub os_sign_in: bool,
}

impl EngineConfig {
    pub fn new(profile_dir: impl Into<PathBuf>) -> Self {
        EngineConfig {
            kind: EngineKind::Auto,
            profile_dir: profile_dir.into(),
            // Blank, so that the page script is in place before Outlook Web loads.
            start_url: "about:blank".to_owned(),
            browser_path: None,
            os_sign_in: true,
        }
    }
}

/// The engine for this OS and configuration. Nothing starts until [`Engine::start`].
pub fn create(config: EngineConfig) -> Arc<dyn Engine> {
    #[cfg(windows)]
    if config.kind == EngineKind::Auto {
        return Arc::new(webview2::WebView2Engine::new(webview2::WebView2Config {
            user_data_dir: config.profile_dir,
            start_url: config.start_url,
            os_sign_in: config.os_sign_in,
        }));
    }
    let mut chromium = chromium::ChromiumConfig::new(config.profile_dir, config.start_url);
    chromium.executable = config.browser_path;
    Arc::new(chromium::ChromiumEngine::new(chromium))
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A channel to a page, with its protocol events when they were asked for.
pub type OpenedPage = (CdpChannel, Option<CdpEvents>);

/// A web engine Rustlook starts, shows for the sign-in, hides afterwards and stops on exit.
pub trait Engine: Send + Sync {
    /// Starts the engine on Outlook Web, or takes over the one a crashed run left behind.
    /// Does nothing when it already runs.
    fn start(&self) -> BoxFuture<'_, Result<(), BridgeError>>;

    /// A channel to the page that holds Outlook Web (or its sign-in page).
    fn open_page(&self, with_events: bool) -> BoxFuture<'_, Result<OpenedPage, BridgeError>>;

    /// Starts the engine with nothing on screen, for a session that is expected to be
    /// there.
    fn start_hidden(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            self.start().await?;
            self.hide().await
        })
    }

    /// Shows the window, for the user to sign in. An engine may start again to do so: the
    /// page is then a new one, on the start page.
    fn show(&self) -> BoxFuture<'_, Result<(), BridgeError>>;

    /// Hides the window. The page keeps running and answering, or, for an engine that
    /// starts again without window, a new page runs on the start page.
    fn hide(&self) -> BoxFuture<'_, Result<(), BridgeError>>;

    /// Whether the window the user signs in with is still there. `false` once the user
    /// closed it.
    fn is_shown(&self) -> BoxFuture<'_, bool>;

    /// Whether the engine process is alive and answers.
    fn is_running(&self) -> BoxFuture<'_, bool>;

    /// Whether a sign-in that lives in session cookies is still there after a restart of
    /// the engine. Where it is not, the user signs in again at each start unless the
    /// organization lets the sign-in persist or the OS signs in by itself.
    fn keeps_session_cookies(&self) -> bool {
        true
    }

    /// Stops the engine and closes its debugging port. The session stays in the profile.
    fn stop(&self) -> BoxFuture<'_, Result<(), BridgeError>>;

    /// Stops the engine and deletes its profile, and the session with it.
    fn forget(&self) -> BoxFuture<'_, Result<(), BridgeError>>;
}

/// How long a profile may stay in use after its engine stopped: the last processes of a
/// browser end a moment after the first.
const PROFILE_RELEASE: Duration = Duration::from_secs(5);
const PROFILE_POLL: Duration = Duration::from_millis(100);

/// Deletes the profile of an engine that has stopped.
async fn delete_profile(folder: &Path) -> Result<(), BridgeError> {
    let deadline = tokio::time::Instant::now() + PROFILE_RELEASE;
    loop {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) if tokio::time::Instant::now() >= deadline => {
                return Err(BridgeError::NoEngine(format!(
                    "cannot delete the browser profile {}: {error}",
                    folder.display()
                )));
            }
            Err(_) => tokio::time::sleep(PROFILE_POLL).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_deleted_profile_leaves_nothing_and_may_be_gone_already() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("browser-profile");
        std::fs::create_dir_all(profile.join("Default")).unwrap();
        std::fs::write(profile.join("Default/Cookies"), "session").unwrap();
        delete_profile(&profile).await.unwrap();
        assert!(!profile.exists());
        assert!(root.path().exists());
        delete_profile(&profile).await.unwrap();
    }
}

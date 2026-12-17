//! The web view the open message is drawn in, where the OS has one GPUI can host (macOS and
//! Windows). It shows a message the way Outlook does: with its colours, fonts and layout.
//!
//! The view is a native child of the window, laid over the place GPUI gives the body of the
//! message. It is only ever given pages built by `rustlook_core::html::web_page`, whose
//! policy allows no script and no network: the view fetches nothing, runs nothing of the
//! message, keeps nothing on disk, and never navigates. A click on a link is handed to the
//! default browser.
//!
//! Where there is no such view (Linux, the tests), `MailView::new` gives `None` and the
//! message is drawn with native widgets, as before.

/// How far to scroll the message.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollBy {
    Lines(i32),
    Pages(i32),
    Top,
    Bottom,
}

/// Rustlook's own script in every page: once a click in the message is done (and nothing is
/// selected to copy), or a key is pressed that is not a shortcut, the keys go back to the
/// window, so that `j`, `k` and the others keep working. The page's policy forbids every
/// script of the message; this one is the view's, not the page's.
#[cfg(any(target_os = "macos", windows))]
const GIVE_KEYS_BACK: &str = "(() => {\
  const back = () => window.ipc && window.ipc.postMessage('release');\
  document.addEventListener('mouseup', () => { if (!String(window.getSelection())) back(); }, true);\
  document.addEventListener('keydown', (e) => { if (!e.metaKey && !e.ctrlKey) back(); }, true);\
})();";

/// Whether a click on a link may leave Rustlook for the default browser.
#[cfg(any(target_os = "macos", windows, test))]
fn opens_outside(url: &str) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    ["http://", "https://", "mailto:", "tel:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

/// The script that scrolls the page. It is Rustlook's own, run from outside the page: the
/// policy of the page forbids every script the message could carry.
#[cfg(any(target_os = "macos", windows, test))]
fn scroll_script(amount: ScrollBy) -> String {
    match amount {
        ScrollBy::Lines(lines) => format!("window.scrollBy(0, {});", lines * 48),
        ScrollBy::Pages(pages) => {
            format!("window.scrollBy(0, {pages} * Math.max(100, window.innerHeight - 60));")
        }
        ScrollBy::Top => "window.scrollTo(0, 0);".to_owned(),
        ScrollBy::Bottom => "window.scrollTo(0, document.documentElement.scrollHeight);".to_owned(),
    }
}

#[cfg(any(target_os = "macos", windows))]
mod native {
    use std::rc::Rc;

    use gpui_kit::{App, Bounds, Pixels, Task, Window};
    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::raw_window_handle::HasWindowHandle;
    use wry::{NewWindowResponse, Rect, WebViewBuilder};

    use super::{ScrollBy, opens_outside, scroll_script};

    pub struct MailView {
        webview: Rc<wry::WebView>,
        /// The page on screen, so that the same one is not loaded twice.
        shown: Option<String>,
        visible: bool,
        bounds: Option<Bounds<Pixels>>,
        _links: Task<()>,
        _keys: Task<()>,
    }

    impl MailView {
        /// Creates the view inside `window`, hidden. `None` when the OS gives no web view.
        pub fn new(window: &mut Window, cx: &mut App) -> Option<Self> {
            let (links, mut clicked) = tokio::sync::mpsc::unbounded_channel::<String>();
            let new_window_links = links.clone();
            let (released, mut release) = tokio::sync::mpsc::unbounded_channel::<()>();
            let builder = WebViewBuilder::new()
                .with_visible(false)
                .with_incognito(true)
                .with_devtools(false)
                .with_clipboard(false)
                .with_hotkeys_zoom(false)
                .with_accept_first_mouse(true)
                .with_html("<!doctype html><html><body></body></html>")
                .with_initialization_script(super::GIVE_KEYS_BACK)
                .with_ipc_handler(move |request| {
                    if request.body() == "release" {
                        let _ = released.send(());
                    }
                })
                // The view never leaves the page Rustlook gave it.
                .with_navigation_handler(move |url| {
                    if url.starts_with("about:") {
                        return true;
                    }
                    if opens_outside(&url) {
                        let _ = links.send(url);
                    }
                    false
                })
                .with_new_window_req_handler(move |url, _| {
                    if opens_outside(&url) {
                        let _ = new_window_links.send(url);
                    }
                    NewWindowResponse::Deny
                });
            let handle = window.window_handle().ok()?;
            let webview = match builder.build_as_child(&handle) {
                Ok(webview) => webview,
                Err(error) => {
                    tracing::warn!(%error, "no web view: messages are drawn natively");
                    return None;
                }
            };
            let webview = Rc::new(webview);
            // Links are opened from GPUI's side, by the default browser.
            let links = cx.spawn(async move |cx| {
                while let Some(url) = clicked.recv().await {
                    cx.update(|cx| cx.open_url(&url));
                }
            });
            let view = webview.clone();
            let keys = cx.spawn(async move |_| {
                while release.recv().await.is_some() {
                    let _ = view.focus_parent();
                }
            });
            tracing::debug!("messages are drawn in the web view of the OS");
            Some(MailView {
                webview,
                _keys: keys,
                shown: None,
                visible: false,
                bounds: None,
                _links: links,
            })
        }

        /// Shows `page`, a document built by `web_page`.
        pub fn show(&mut self, page: &str) {
            if self.shown.as_deref() != Some(page) {
                if let Err(error) = self.webview.load_html(page) {
                    tracing::warn!(%error, "the message could not be shown in the web view");
                    return;
                }
                tracing::debug!(bytes = page.len(), "web view shows a message");
                self.shown = Some(page.to_owned());
            }
        }

        /// Puts the view over `bounds`, or takes it off the screen.
        pub fn place(&mut self, bounds: Option<Bounds<Pixels>>) {
            let visible = bounds.is_some();
            if let Some(bounds) = bounds
                && self.bounds != Some(bounds)
            {
                let rect = Rect {
                    position: LogicalPosition::new(
                        f64::from(f32::from(bounds.origin.x)),
                        f64::from(f32::from(bounds.origin.y)),
                    )
                    .into(),
                    size: LogicalSize::new(
                        f64::from(f32::from(bounds.size.width)),
                        f64::from(f32::from(bounds.size.height)),
                    )
                    .into(),
                };
                if self.webview.set_bounds(rect).is_ok() {
                    tracing::debug!(?bounds, "web view placed");
                    self.bounds = Some(bounds);
                }
            }
            if self.visible != visible && self.webview.set_visible(visible).is_ok() {
                self.visible = visible;
                if !visible {
                    // The keys go back to the window.
                    let _ = self.webview.focus_parent();
                }
            }
        }

        pub fn scroll(&self, amount: ScrollBy) {
            let _ = self.webview.evaluate_script(&scroll_script(amount));
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod native {
    use gpui_kit::{App, Bounds, Pixels, Window};

    use super::ScrollBy;

    /// There is no web view GPUI can host on this OS.
    pub struct MailView;

    impl MailView {
        pub fn new(_: &mut Window, _: &mut App) -> Option<Self> {
            None
        }

        pub fn show(&mut self, _: &str) {}

        pub fn place(&mut self, _: Option<Bounds<Pixels>>) {}

        pub fn scroll(&self, _: ScrollBy) {}
    }
}

pub use native::MailView;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_mail_and_phone_links_leave_for_the_browser() {
        for url in [
            "https://example.com/a",
            "HTTP://example.com",
            "mailto:ada@example.com",
            "tel:+33123456789",
        ] {
            assert!(opens_outside(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "about:blank",
            "data:text/html,x",
            "smb://server/share",
            "rustlook://x",
            "",
        ] {
            assert!(!opens_outside(url), "{url}");
        }
    }

    #[test]
    fn scrolling_is_a_script_of_rustlook_with_numbers_only() {
        assert_eq!(
            scroll_script(ScrollBy::Lines(-2)),
            "window.scrollBy(0, -96);"
        );
        assert!(scroll_script(ScrollBy::Pages(1)).starts_with("window.scrollBy(0, 1 * "));
        assert_eq!(scroll_script(ScrollBy::Top), "window.scrollTo(0, 0);");
    }
}

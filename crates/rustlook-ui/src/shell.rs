//! What outlives the window: the mailbox, the tray icon and the place of the window.
//!
//! Closing the window leaves Rustlook running when the settings say so and something can
//! bring the window back. The window is closed for good, on every OS: the one that comes
//! back is a new one on the same [`Mailboxes`], so it shows the folder, the search and the
//! message that were there.

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Bounds, Entity, Global,
    TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use rustlook_core::APP_NAME;

use crate::instance::Instance;
use crate::mailboxes::Mailboxes;
use crate::tray::Tray;
use crate::workspace::Workspace;

/// What the tray icon and a second start ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The window, in front.
    Show,
    Quit,
}

struct Shell {
    mailboxes: Entity<Mailboxes>,
    window: Option<AnyWindowHandle>,
    /// A window is on its way.
    opening: bool,
    /// Where the window was last.
    bounds: Option<WindowBounds>,
    tray: Option<Tray>,
    instance: Option<Instance>,
}

impl Global for Shell {}

/// To be called once, before the window is shown.
pub fn init(
    mailboxes: Entity<Mailboxes>,
    tray: Option<Tray>,
    instance: Option<Instance>,
    cx: &mut App,
) {
    cx.set_global(Shell {
        mailboxes,
        window: None,
        opening: false,
        bounds: None,
        tray,
        instance,
    });
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() && !stays(close_to_tray(cx), has_tray(cx)) {
            cx.quit();
        }
    })
    .detach();
}

/// Whether Rustlook goes on without a window. Never when nothing could bring it back.
fn stays(close_to_tray: bool, has_tray: bool) -> bool {
    close_to_tray && has_tray
}

fn close_to_tray(cx: &App) -> bool {
    cx.try_global::<Shell>().is_some_and(|shell| {
        let shown = shell.mailboxes.read(cx).shown();
        shown.read(cx).config().general.close_to_tray
    })
}

/// Whether the desktop shows an icon for Rustlook.
pub fn has_tray(cx: &App) -> bool {
    cx.try_global::<Shell>()
        .is_some_and(|shell| shell.tray.is_some())
}

/// Shows how many messages are unread on the icons of Rustlook, nothing for none.
pub fn show_unread(unread: i64, cx: &App) {
    let Some(shell) = cx.try_global::<Shell>() else {
        return;
    };
    if let Some(tray) = &shell.tray
        && let Err(error) = tray.show_unread(unread)
    {
        tracing::debug!(%error, "the tray icon could not be changed");
    }
    crate::logo::badge_dock(unread);
}

/// Keeps where the window is, for the next one.
pub fn remember_bounds(bounds: WindowBounds, cx: &mut App) {
    if cx.has_global::<Shell>() {
        cx.update_global::<Shell, _>(|shell, _| shell.bounds = Some(bounds));
    }
}

/// Answers the tray icon and the later starts.
pub fn handle(request: Request, cx: &mut App) {
    match request {
        Request::Show => show(cx),
        Request::Quit => cx.quit(),
    }
}

/// Brings the window to the front, a new one if it was closed.
pub fn show(cx: &mut App) {
    let Some(shell) = cx.try_global::<Shell>() else {
        // The app is still starting: its window comes by itself.
        return;
    };
    let (window, opening, mailboxes, bounds) = (
        shell.window,
        shell.opening,
        shell.mailboxes.clone(),
        shell.bounds,
    );
    cx.activate(true);
    let in_front = window.is_some_and(|window| {
        window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    });
    if in_front || opening {
        return;
    }
    cx.update_global::<Shell, _>(|shell, _| shell.opening = true);
    // What came while no window was there.
    mailboxes.update(cx, |mailboxes, cx| mailboxes.check_mail(cx));
    let options = window_options(bounds, cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Workspace::new(mailboxes, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            cx.update_global::<Shell, _>(|shell, _| {
                shell.opening = false;
                shell.window = opened.as_ref().ok().map(|(window, _)| *window);
            });
            if let Err(error) = opened {
                tracing::error!(%error, "the window could not be opened");
                if !has_tray(cx) {
                    cx.quit();
                }
            }
        });
    })
    .detach();
}

/// For the moment the app quits: later starts wait for its end, and the engine behind the
/// each session is closed so that it writes the session to disk.
pub fn shut_down(cx: &mut App) {
    if !cx.has_global::<Shell>() {
        return;
    }
    let mailboxes = cx.update_global::<Shell, _>(|shell, _| {
        if let Some(instance) = &mut shell.instance {
            instance.stop_listening();
        }
        // Taken down by hand: Windows would keep the icon of a process that is gone.
        shell.tray = None;
        shell.mailboxes.clone()
    });
    mailboxes.update(cx, |mailboxes, cx| mailboxes.disconnect(cx));
}

fn window_options(bounds: Option<WindowBounds>, cx: &App) -> WindowOptions {
    let bounds = bounds.unwrap_or_else(|| {
        WindowBounds::Windowed(Bounds::centered(None, size(px(1360.0), px(860.0)), cx))
    });
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(900.0), px(520.0))),
        // The blue bar at the top is the title bar: the window draws its own.
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..TitleBar::title_bar_options()
        }),
        // On Linux, the desktop entry of this name gives the window its icon.
        app_id: Some("rustlook".into()),
        ..WindowOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::stays;

    #[test]
    fn rustlook_only_stays_without_a_window_when_something_can_bring_it_back() {
        assert!(stays(true, true));
        assert!(!stays(true, false), "no icon: nothing to click");
        assert!(!stays(false, true), "the settings say to quit");
        assert!(!stays(false, false));
    }
}

//! The window closes and comes back, on the demo mailbox: what was on screen is still there
//! and nothing that was typed is lost.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext};
use rustlook_core::config::Config;
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::store::Store;
use rustlook_ui::i18n::{self, Lang};
use rustlook_ui::keymap;
use rustlook_ui::mailboxes::Mailboxes;
use rustlook_ui::shell::{self, Request};
use rustlook_ui::state::AppState;

/// 2027-01-15T12:00:00Z
const NOW: i64 = 1_800_014_400_000;

struct App {
    state: Entity<AppState>,
    source: Arc<DemoSource>,
}

impl App {
    /// The app as `run` starts it, with its window open, without a tray icon.
    fn start(cx: &mut TestAppContext) -> App {
        i18n::set_language(Lang::En);
        let source = Arc::new(DemoSource::sample(NOW, 0));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let engine = MailEngine::new(store, source.clone(), SyncOptions::default());
        let state = cx.update(|cx| {
            gpui_kit::init(cx);
            keymap::init(cx, &BTreeMap::new());
            let state = cx.new(|cx| {
                let mut state = AppState::new(engine, Config::default(), true);
                state.load_cache(cx);
                state.sync(cx);
                state
            });
            shell::init(Mailboxes::only(state.clone(), cx), None, None, cx);
            shell::handle(Request::Show, cx);
            state
        });
        cx.run_until_parked();
        App { state, source }
    }

    fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
        let windows = cx.windows();
        assert_eq!(windows.len(), 1, "one window, and only one");
        windows[0]
    }

    fn show(cx: &mut TestAppContext) {
        cx.update(|cx| shell::handle(Request::Show, cx));
        cx.run_until_parked();
    }

    /// The user clicks the button that closes the window.
    fn close(cx: &mut TestAppContext) {
        let window = App::window(cx);
        if VisualTestContext::from_window(window, cx).simulate_close() {
            cx.update_window(window, |_, window, _| window.remove_window())
                .unwrap();
        }
        cx.run_until_parked();
    }

    fn press(cx: &mut TestAppContext, keys: &str) {
        let window = App::window(cx);
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.simulate_keystrokes(window, keys);
        cx.run_until_parked();
    }

    fn type_text(cx: &mut TestAppContext, text: &str) {
        let window = App::window(cx);
        cx.simulate_input(window, text);
        cx.run_until_parked();
    }

    /// The subjects of the drafts the tests wrote, on the "server".
    fn drafts(&self) -> Vec<String> {
        self.source
            .server_folder("drafts")
            .into_iter()
            .filter(|id| id.starts_with("draft-"))
            .map(|id| self.source.server_message(&id).unwrap().1.subject)
            .collect()
    }
}

fn write_a_message(cx: &mut TestAppContext, subject: &str) {
    App::press(cx, "c");
    App::type_text(cx, "grace.hopper@example.com");
    App::press(cx, "tab tab");
    App::type_text(cx, subject);
}

#[gpui_kit::test]
fn asking_for_the_window_twice_shows_one(cx: &mut TestAppContext) {
    App::start(cx);
    let window = App::window(cx);
    cx.update(|cx| {
        shell::handle(Request::Show, cx);
        shell::handle(Request::Show, cx);
    });
    cx.run_until_parked();
    assert_eq!(App::window(cx), window);

    App::close(cx);
    assert!(cx.windows().is_empty());
    cx.update(|cx| {
        shell::handle(Request::Show, cx);
        shell::handle(Request::Show, cx);
    });
    cx.run_until_parked();
    assert_ne!(App::window(cx), window);
}

#[gpui_kit::test]
fn the_window_comes_back_on_what_it_showed(cx: &mut TestAppContext) {
    let app = App::start(cx);
    App::press(cx, "/");
    App::type_text(cx, "the");
    App::press(cx, "enter");
    let shown = |state: &AppState| {
        (
            state.search.as_ref().map(|search| search.text.clone()),
            state.selected,
            state.opened.as_ref().map(|opened| opened.message.id),
        )
    };
    let before = cx.update(|cx| shown(app.state.read(cx)));
    assert_eq!(before.0.as_deref(), Some("the"));
    assert!(before.1.is_some());

    App::close(cx);
    App::show(cx);
    assert_eq!(cx.update(|cx| shown(app.state.read(cx))), before);

    // The keyboard works in the new window, and its search field knows of the search.
    App::press(cx, "escape");
    assert_eq!(cx.update(|cx| shown(app.state.read(cx)).0), None);
    let selected = cx.update(|cx| app.state.read(cx).selected);
    App::press(cx, "j");
    assert_ne!(cx.update(|cx| app.state.read(cx).selected), selected);
}

#[gpui_kit::test]
fn mail_is_checked_when_the_window_comes_back(cx: &mut TestAppContext) {
    let app = App::start(cx);
    App::close(cx);
    app.source.clear_calls();
    App::show(cx);
    assert!(!app.source.calls().is_empty());
}

#[gpui_kit::test]
fn closing_the_window_saves_the_message_being_written(cx: &mut TestAppContext) {
    let app = App::start(cx);
    write_a_message(cx, "Half way");
    assert!(app.drafts().is_empty(), "typed a moment ago");
    App::close(cx);
    assert_eq!(app.drafts(), ["Half way"]);
    assert!(cx.windows().is_empty(), "then the window closes by itself");
}

#[gpui_kit::test]
fn the_window_stays_while_its_message_cannot_be_saved(cx: &mut TestAppContext) {
    let app = App::start(cx);
    write_a_message(cx, "Offline");
    app.source.set_offline(true);
    App::close(cx);
    let window = App::window(cx);

    // Typing on and closing the pane once the server is back leaves the window alone.
    App::type_text(cx, " no more");
    app.source.set_offline(false);
    App::press(cx, "escape");
    assert_eq!(app.drafts(), ["Offline no more"]);
    assert_eq!(App::window(cx), window);

    // Asked twice, the window closes all the same: the user was told.
    write_a_message(cx, "Given up");
    app.source.set_offline(true);
    App::close(cx);
    App::window(cx);
    App::close(cx);
    assert!(cx.windows().is_empty());
}

#[gpui_kit::test]
fn escape_keeps_a_message_that_cannot_be_saved_until_it_is_pressed_again(cx: &mut TestAppContext) {
    let app = App::start(cx);
    write_a_message(cx, "Offline");
    app.source.set_offline(true);
    App::press(cx, "escape");
    app.source.set_offline(false);
    App::press(cx, "escape");
    assert_eq!(app.drafts(), ["Offline"], "nothing was lost");
}

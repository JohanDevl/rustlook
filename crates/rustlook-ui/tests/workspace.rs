//! The main window, driven by the keyboard as a user would, on the demo mailbox.
//!
//! Each test mounts the real [`Workspace`] in a headless window and sends real key events,
//! so the key bindings, the focus and the handlers are all in play.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Entity, TestAppContext, Window, WindowHandle, px, size};
use rustlook_core::config::Config;
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::store::{FolderKind, Store};
use rustlook_ui::i18n::{self, Lang};
use rustlook_ui::keymap;
use rustlook_ui::state::{Activity, AppState, Body};
use rustlook_ui::workspace::Workspace;

/// 2027-01-15T12:00:00Z
const NOW: i64 = 1_800_014_400_000;

/// How the mailbox of a test differs from the plain demo mailbox.
#[derive(Default)]
struct Mailbox {
    /// The mailbox has a connection to open first, as the real one has.
    with_session: bool,
    /// That connection has no session yet: the user has to sign in.
    signed_out: bool,
    /// Nothing may be changed in the mailbox.
    read_only: bool,
}

struct App {
    window: WindowHandle<Root>,
    state: Entity<AppState>,
    source: Arc<DemoSource>,
}

impl App {
    /// The app on the demo mailbox, synced, with its window open.
    fn start(cx: &mut TestAppContext) -> App {
        App::start_with(cx, Config::default())
    }

    fn start_with(cx: &mut TestAppContext, config: Config) -> App {
        App::start_on(cx, config, Mailbox::default())
    }

    fn start_on(cx: &mut TestAppContext, config: Config, mailbox: Mailbox) -> App {
        i18n::set_language(Lang::En);
        cx.update(|cx| {
            gpui_kit::init(cx);
            keymap::init(cx, &BTreeMap::new());
        });
        let source = Arc::new(DemoSource::sample(NOW, 0));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut engine = MailEngine::new(store, source.clone(), SyncOptions::default());
        if mailbox.read_only {
            engine = engine.read_only();
        }
        source.set_signed_out(mailbox.signed_out);
        let with_session = mailbox.with_session || mailbox.signed_out;
        let session = source.clone();
        let state = cx.new(|cx| {
            let mut state = AppState::new(engine, config, true);
            if with_session {
                state = state.with_session(session);
            }
            state.load_cache(cx);
            state.sync(cx);
            state
        });
        cx.run_until_parked();
        let window_state = state.clone();
        let window = cx.open_window(size(px(1280.), px(820.)), move |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(window_state, window, cx));
            Root::new(workspace, window, cx)
        });
        cx.run_until_parked();
        App {
            window,
            state,
            source,
        }
    }

    /// Runs `interact` in the window, then lets the background work finish.
    fn in_window(
        &self,
        cx: &mut TestAppContext,
        interact: impl FnOnce(&mut Window, &mut gpui_kit::App),
    ) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            interact(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Presses keys one after the other, e.g. `["g", "i"]`.
    fn press(&self, cx: &mut TestAppContext, keys: &[&str]) {
        for key in keys {
            let key = key.replace(
                "secondary-",
                if cfg!(target_os = "macos") {
                    "cmd-"
                } else {
                    "ctrl-"
                },
            );
            self.in_window(cx, |window, cx| window.press(&key, cx));
        }
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.in_window(cx, |window, cx| window.input(text, cx));
    }

    fn read<T>(&self, cx: &mut TestAppContext, read: impl FnOnce(&AppState) -> T) -> T {
        cx.update(|cx| read(self.state.read(cx)))
    }

    /// The server id of the selected message.
    fn selected(&self, cx: &mut TestAppContext) -> Option<String> {
        self.read(cx, |state| {
            let id = state.selected?;
            state
                .listed()
                .into_iter()
                .find(|message| message.id == id)
                .map(|message| message.remote_id.clone())
        })
    }

    fn listed(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |state| {
            state
                .listed()
                .into_iter()
                .map(|message| message.remote_id.clone())
                .collect()
        })
    }

    fn open_folder(&self, cx: &mut TestAppContext) -> FolderKind {
        self.read(cx, |state| {
            state.folder().map(|folder| folder.kind).unwrap()
        })
    }

    fn open_folder_id(&self, cx: &mut TestAppContext) -> String {
        self.read(cx, |state| {
            state
                .folder()
                .map(|folder| folder.remote_id.clone())
                .unwrap()
        })
    }
}

#[gpui_kit::test]
fn it_starts_on_the_inbox_with_nothing_open(cx: &mut TestAppContext) {
    let app = App::start(cx);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
    assert_eq!(app.listed(cx).len(), 7);
    assert_eq!(app.selected(cx), None);
    assert!(app.read(cx, |state| state.opened.is_none()));
    assert_eq!(
        app.read(cx, |state| state
            .account
            .as_ref()
            .map(|account| account.address.clone())),
        Some("demo.user@example.com".to_owned())
    );
}

#[gpui_kit::test]
fn j_and_k_walk_the_list_and_open_what_they_select(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    let (ready, read) = app.read(cx, |state| {
        let opened = state.opened.as_ref().unwrap();
        (
            matches!(opened.body, Body::Ready { .. }),
            opened.message.is_read,
        )
    });
    assert!(ready, "the body is shown");
    assert!(read, "reading a message marks it read");
    assert!(
        app.source.server_message("demo-01").unwrap().1.is_read,
        "on the server too"
    );

    app.press(cx, &["j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));
    app.press(cx, &["k"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
    app.press(cx, &["k", "k", "k"]);
    assert_eq!(
        app.selected(cx).as_deref(),
        Some("demo-01"),
        "the list does not wrap"
    );
}

#[gpui_kit::test]
fn enter_opens_the_first_message_then_moves_on_to_the_reading_pane(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["enter"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    // The reading pane has the keys now: the arrows scroll the message, they do not walk
    // the list.
    app.press(cx, &["down"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    // Escape goes back to the list, where the arrows walk it again.
    app.press(cx, &["escape", "down"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
}

#[gpui_kit::test]
fn the_arrows_work_like_j_and_k_in_the_list(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["down", "down"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
    app.press(cx, &["up"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
}

#[gpui_kit::test]
fn archive_delete_flag_and_unread_from_the_keyboard(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "e"]);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "archive");
    assert_eq!(
        app.selected(cx).as_deref(),
        Some("demo-02"),
        "the next message takes its place"
    );
    assert!(!app.listed(cx).contains(&"demo-01".to_owned()));

    app.press(cx, &["#"]);
    assert_eq!(app.source.server_message("demo-02").unwrap().0, "deleted");
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));

    app.press(cx, &["s"]);
    assert!(app.source.server_message("demo-03").unwrap().1.is_flagged);
    app.press(cx, &["s"]);
    assert!(!app.source.server_message("demo-03").unwrap().1.is_flagged);

    app.press(cx, &["u"]);
    assert!(!app.source.server_message("demo-03").unwrap().1.is_read);
    app.press(cx, &["u"]);
    assert!(app.source.server_message("demo-03").unwrap().1.is_read);

    app.press(cx, &["delete"]);
    assert_eq!(app.source.server_message("demo-03").unwrap().0, "deleted");
    assert_eq!(app.read(cx, |state| state.pending_actions), 0);
}

#[gpui_kit::test]
fn g_then_a_letter_goes_to_a_folder(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    app.press(cx, &["g", "s"]);
    assert_eq!(app.open_folder(cx), FolderKind::Sent);
    assert_eq!(app.listed(cx), ["demo-08"]);
    assert!(
        app.read(cx, |state| state.opened.is_none()),
        "the reading pane is cleared"
    );
    app.press(cx, &["g", "d"]);
    assert_eq!(app.open_folder(cx), FolderKind::Drafts);
    app.press(cx, &["g", "i"]);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
}

#[gpui_kit::test]
fn the_folder_pane_is_walked_with_the_arrows(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["secondary-1", "down", "down"]);
    assert_eq!(app.open_folder_id(cx), "sent");
    app.press(cx, &["j"]);
    assert_eq!(
        app.open_folder_id(cx),
        "deleted",
        "j and k follow the pane that has the focus"
    );
    app.press(cx, &["up", "k"]);
    assert_eq!(app.open_folder_id(cx), "drafts");
    // Enter goes to the messages of the folder.
    app.press(cx, &["enter", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-09"));
}

#[gpui_kit::test]
fn search_filters_the_list_and_letters_typed_there_are_not_commands(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    app.press(cx, &["/"]);
    // Every letter of this word is a shortcut outside the search field.
    app.type_text(cx, "release");
    assert_eq!(app.listed(cx), ["demo-08", "demo-01"]);
    assert_eq!(
        app.source.server_message("demo-01").unwrap().0,
        "inbox",
        "typing `e` did not archive anything"
    );
    app.press(cx, &["enter"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-08"));

    app.press(cx, &["escape"]);
    assert!(app.read(cx, |state| state.search.is_none()));
    assert_eq!(app.listed(cx).len(), 7, "back to the inbox");
}

#[gpui_kit::test]
fn search_understands_operators_and_accents(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["/"]);
    app.type_text(cx, "from:ada dejeuner");
    assert!(app.listed(cx).is_empty());
    app.in_window(cx, |window, cx| {
        for _ in 0.."from:ada dejeuner".len() {
            window.press("backspace", cx);
        }
    });
    app.type_text(cx, "from:katherine dejeuner");
    assert_eq!(app.listed(cx), ["demo-06"]);
}

#[gpui_kit::test]
fn the_palette_runs_commands_and_opens_folders(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["secondary-k"]);
    app.type_text(cx, "sent");
    app.press(cx, &["enter"]);
    assert_eq!(app.open_folder(cx), FolderKind::Sent);

    app.press(cx, &["g", "i", "j"]);
    app.press(cx, &["secondary-k"]);
    app.type_text(cx, "flag");
    app.press(cx, &["enter"]);
    assert!(
        !app.source.server_message("demo-01").unwrap().1.is_flagged,
        "demo-01 was flagged: the command unflagged it"
    );
}

#[gpui_kit::test]
fn v_moves_the_selected_message_to_the_folder_picked(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "v"]);
    app.type_text(cx, "rustlook");
    app.press(cx, &["enter"]);
    assert_eq!(
        app.source.server_message("demo-01").unwrap().0,
        "projects-rustlook"
    );
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
    // And the list has the keyboard again.
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));
}

#[gpui_kit::test]
fn remote_pictures_stay_blocked_until_asked_for(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));
    let blocked = |state: &AppState| match &state.opened.as_ref().unwrap().body {
        Body::Ready {
            blocked_images,
            html,
            ..
        } => (*blocked_images, html.contains("cdn.example.net")),
        other => panic!("the body is {other:?}"),
    };
    assert_eq!(app.read(cx, blocked), (1, false));
    app.press(cx, &["i"]);
    assert_eq!(app.read(cx, blocked), (0, true));
}

#[gpui_kit::test]
fn a_trusted_sender_shows_its_pictures_at_once(cx: &mut TestAppContext) {
    let mut config = Config::default();
    config.trust_sender("example.weekly@example.com");
    let app = App::start_with(cx, config);
    app.press(cx, &["j", "j", "j"]);
    let html = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
        Body::Ready { html, .. } => html.clone(),
        other => panic!("the body is {other:?}"),
    });
    assert!(html.contains("cdn.example.net/hero.jpg"), "{html}");
}

#[gpui_kit::test]
fn a_refused_action_comes_back_and_is_reported(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    app.source.refuse_next("the archive is full");
    app.press(cx, &["e"]);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "inbox");
    assert!(
        app.listed(cx).contains(&"demo-01".to_owned()),
        "the message is back in the list"
    );
    let failure = app.read(cx, |state| {
        state
            .failed_actions
            .first()
            .and_then(|entry| entry.last_error.clone())
    });
    assert!(failure.unwrap().contains("the archive is full"));
}

#[gpui_kit::test]
fn offline_actions_wait_and_show_in_the_status(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    app.source.set_offline(true);
    app.press(cx, &["e"]);
    // The archive, and the read mark of the next message, whose body was fetched ahead.
    assert_eq!(app.read(cx, |state| state.pending_actions), 2);
    assert_eq!(
        app.read(cx, |state| state.activity.clone()),
        rustlook_ui::state::Activity::Offline
    );
    assert!(
        !app.listed(cx).contains(&"demo-01".to_owned()),
        "the list shows the user's intent"
    );
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "inbox");
}

#[gpui_kit::test]
fn a_mailbox_with_a_session_connects_before_it_syncs(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        with_session: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    assert_eq!(app.listed(cx).len(), 7);
    let calls = app.source.calls();
    assert_eq!(
        calls.first().map(String::as_str),
        Some("connect"),
        "{calls:?}"
    );
    assert!(!calls.contains(&"sign_in".to_owned()), "{calls:?}");

    // Once it answered, the connection is not opened again for every sync.
    app.source.clear_calls();
    app.press(cx, &["secondary-r"]);
    let calls = app.source.calls();
    assert!(
        !calls.is_empty() && !calls.contains(&"connect".to_owned()),
        "{calls:?}"
    );
}

#[gpui_kit::test]
fn without_a_session_the_window_offers_to_sign_in_and_enter_does_it(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        signed_out: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    assert_eq!(
        app.read(cx, |state| state.activity.clone()),
        Activity::SignInRequired
    );
    assert!(app.read(cx, |state| state.can_sign_in() && state.account.is_none()));
    assert!(app.listed(cx).is_empty());
    // Nothing was asked of the mailbox, and nobody was sent to a sign-in page unasked.
    assert_eq!(app.source.calls(), ["connect"]);

    app.press(cx, &["enter"]);
    assert_eq!(app.read(cx, |state| state.activity.clone()), Activity::Idle);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
    assert_eq!(app.listed(cx).len(), 7);
    let calls = app.source.calls();
    assert_eq!(&calls[..3], ["connect", "sign_in", "connect"], "{calls:?}");

    // With a mailbox on screen, Enter opens messages again.
    app.press(cx, &["enter"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
}

#[gpui_kit::test]
fn a_session_that_expires_is_offered_again_without_losing_the_screen(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        with_session: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.source.set_signed_out(true);
    app.press(cx, &["secondary-r"]);
    assert_eq!(
        app.read(cx, |state| state.activity.clone()),
        Activity::SignInRequired
    );
    assert_eq!(app.listed(cx).len(), 7, "the cache stays on screen");
    assert!(app.read(cx, |state| state.can_sign_in()));

    // The palette has the command.
    app.press(cx, &["secondary-k"]);
    app.type_text(cx, "sign in");
    app.press(cx, &["enter"]);
    assert_eq!(app.read(cx, |state| state.activity.clone()), Activity::Idle);
}

#[gpui_kit::test]
fn a_read_only_mailbox_is_read_and_never_changed(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        read_only: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    let before = app.source.server_message("demo-01").unwrap();
    assert!(!before.1.is_read, "the first demo message is unread");

    // Reading it does not mark it read.
    app.press(cx, &["j"]);
    assert!(app.read(cx, |state| matches!(
        state.opened.as_ref().map(|opened| &opened.body),
        Some(Body::Ready { .. })
    )));
    // None of the keys that change the mailbox does anything.
    app.press(cx, &["e", "#", "u", "s", "v"]);
    assert_eq!(app.listed(cx).len(), 7);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    assert_eq!(app.read(cx, |state| state.pending_actions), 0);
    assert_eq!(app.read(cx, |state| state.activity.clone()), Activity::Idle);
    assert_eq!(app.source.server_message("demo-01").unwrap(), before);
    for call in app.source.calls() {
        let name = call.split(' ').next().unwrap_or_default();
        assert!(
            ["mailbox", "folders", "messages", "body"].contains(&name),
            "{call} is not a read"
        );
    }
}

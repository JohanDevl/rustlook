//! The main window, driven by the keyboard as a user would, on the demo mailbox.
//!
//! Each test mounts the real [`Workspace`] in a headless window and sends real key events,
//! so the key bindings, the focus and the handlers are all in play.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use gpui_kit::base::Root;
use gpui_kit::test::{ElementSnapshot, TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{
    AppContext as _, Entity, SystemNotification, SystemNotificationResponse, TestAppContext,
    VisualTestContext, Window, WindowHandle, px, size,
};
use jiff::tz::TimeZone;
use rustlook_core::compose::Draft;
use rustlook_core::config::Config;
use rustlook_core::config::{
    CalendarView, Engine, EngineKind, Notifications, RemotePictures, UpdateChannel, Write,
};
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
use rustlook_core::source::{BodyContent, Key, Value, Writes};
use rustlook_core::store::{FolderKind, NewMessage, Recipient, Standing, Store};
use rustlook_core::update::{Asset, Build, Package, Release};
use rustlook_mcp::Machine;
use rustlook_ui::compose::{ComposeView, Status};
use rustlook_ui::dates::Clock;
use rustlook_ui::i18n::{self, Lang};
use rustlook_ui::keymap;
use rustlook_ui::mailboxes::{Host, Mailboxes};
use rustlook_ui::notifications;
use rustlook_ui::state::{
    Activity, AppState, Body, Density, EngineRuntime, MeetingView, Saved, ServerSearch,
    ServerStatus,
};
use rustlook_ui::updates::{Source, Status as UpdateStatus, Updates};
use rustlook_ui::workspace::Workspace;

/// 2027-01-15T12:00:00Z
const NOW: i64 = 1_800_014_400_000;

/// It is always noon on Friday 15 January 2027, whatever the computer says.
fn clock() -> Clock {
    Clock::Stopped(NOW, TimeZone::UTC)
}

/// How the mailbox of a test differs from the plain demo mailbox.
#[derive(Default)]
struct Mailbox {
    /// The window is in French, not in English.
    french: bool,
    /// The mailbox has a connection to open first, as the real one has.
    with_session: bool,
    /// That connection has no session yet: the user has to sign in.
    signed_out: bool,
    /// Nothing may be changed in the mailbox.
    read_only: bool,
    /// Only these changes may be made in the mailbox.
    writes: Option<Writes>,
    /// Where the settings changed from the window are saved.
    config_path: Option<std::path::PathBuf>,
    /// The inbox also has messages about meetings.
    meetings: bool,
    /// The calendar has the events of the demo.
    events: bool,
    /// How many short messages the inbox has on top of the demo ones, to need scrolling.
    filler: usize,
    /// How Rustlook is installed and where its updates come from, when it has any.
    updates: Option<(Package, Arc<Published>)>,
    /// The home of a user who works with agents. Never the real one.
    agents_home: Option<std::path::PathBuf>,
    /// Where more mailboxes come from, when some can be added.
    host: Option<Rc<dyn Host>>,
}

/// The language is one for the whole process, and the tests share it: those in English run
/// together, one in French runs alone.
static LANGUAGE: RwLock<()> = RwLock::new(());

enum LanguageGuard {
    Shared(#[allow(dead_code)] RwLockReadGuard<'static, ()>),
    Alone(#[allow(dead_code)] RwLockWriteGuard<'static, ()>),
}

impl LanguageGuard {
    fn take(french: bool) -> Self {
        let guard = if french {
            LanguageGuard::Alone(LANGUAGE.write().unwrap_or_else(PoisonError::into_inner))
        } else {
            LanguageGuard::Shared(LANGUAGE.read().unwrap_or_else(PoisonError::into_inner))
        };
        i18n::set_language(if french { Lang::Fr } else { Lang::En });
        guard
    }
}

struct App {
    _language: LanguageGuard,
    window: WindowHandle<Root>,
    workspace: Entity<Workspace>,
    /// Where the attachments the tests open are downloaded. Gone with the test.
    files: tempfile::TempDir,
    /// The first mailbox, and its "server".
    state: Entity<AppState>,
    source: Arc<DemoSource>,
    mailboxes: Entity<Mailboxes>,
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
        let language = LanguageGuard::take(mailbox.french);
        cx.update(|cx| {
            gpui_kit::init(cx);
            keymap::init(cx, &BTreeMap::new());
        });
        if mailbox.agents_home.is_some() {
            // Agents work on the threads of tokio, which wake the test when they like.
            cx.executor().allow_parking();
        }
        let source = Arc::new(DemoSource::sample(NOW, mailbox.filler));
        if mailbox.meetings {
            source.add_sample_meetings(NOW);
        }
        if mailbox.events {
            source.add_sample_events(NOW, &TimeZone::UTC);
        }
        let store = Arc::new(Store::open_in_memory().unwrap());
        let files = tempfile::tempdir().unwrap();
        let mut engine = MailEngine::new(store, source.clone(), SyncOptions::default())
            .with_attachment_dir(files.path());
        if mailbox.read_only {
            engine = engine.read_only();
        }
        if let Some(writes) = mailbox.writes {
            engine = engine.allowing(writes);
        }
        source.set_signed_out(mailbox.signed_out);
        let with_session = mailbox.with_session || mailbox.signed_out;
        let session = source.clone();
        let updates = mailbox.updates.map(|(package, source)| {
            let build = Build::new("v0.2.0", "2026-12-17T14:30:55Z").unwrap();
            let settings = config.updates.clone();
            cx.new(|cx| {
                let runtime = EngineRuntime::Gpui;
                let mut updates = Updates::new(build, package, source, runtime, &settings);
                updates.start(cx);
                updates
            })
        });
        let state = cx.new(|cx| {
            let mut state = AppState::new(engine, config, true).with_clock(clock());
            if let Some(updates) = updates {
                state = state.with_updates(updates);
            }
            if with_session {
                state = state.with_session(session);
            }
            if let Some(path) = mailbox.config_path {
                state = state.with_config_path(path);
            }
            if let Some(home) = mailbox.agents_home {
                let folder = home.join("rustlook");
                let programs = vec![home.join("bin"), "/bin".into(), "/usr/bin".into()];
                state = state.with_agents(Machine { home, programs }, folder, cx);
            }
            state.load_cache(cx);
            state.sync(cx);
            state
        });
        cx.run_until_parked();
        let mailboxes = cx.update(|cx| {
            let mailboxes = Mailboxes::new(state.clone(), Vec::new(), mailbox.host, cx);
            notifications::identify(cx);
            notifications::init(mailboxes.clone(), cx);
            mailboxes
        });
        let window_mailboxes = mailboxes.clone();
        let mounted = Rc::new(RefCell::new(None));
        let slot = mounted.clone();
        let window = cx.open_window(size(px(1280.), px(820.)), move |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(window_mailboxes, window, cx));
            *slot.borrow_mut() = Some(workspace.clone());
            Root::new(workspace, window, cx)
        });
        cx.run_until_parked();
        let workspace = mounted.borrow_mut().take().expect("the window was built");
        App {
            _language: language,
            window,
            workspace,
            files,
            state,
            source,
            mailboxes,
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

    /// Whether a message is being written.
    fn composing(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.workspace.read(cx).compose().is_some())
    }

    /// Looks at the compose pane, with its fields read into the draft.
    fn compose<T>(
        &self,
        cx: &mut TestAppContext,
        read: impl FnOnce(&mut ComposeView, &mut gpui_kit::Context<ComposeView>) -> T,
    ) -> T {
        let compose = cx
            .update(|cx| self.workspace.read(cx).compose().cloned())
            .expect("a message is being written");
        let value = cx.update(|cx| compose.update(cx, read));
        cx.run_until_parked();
        value
    }

    fn draft(&self, cx: &mut TestAppContext) -> Draft {
        self.compose(cx, |compose, cx| compose.draft(cx).clone())
    }

    /// The messages of a folder on the "server" that are not part of the demo mailbox.
    fn written(&self, folder: &str) -> Vec<NewMessage> {
        self.source
            .server_folder(folder)
            .into_iter()
            .filter(|id| id.starts_with("draft-"))
            .map(|id| self.source.server_message(&id).unwrap().1)
            .collect()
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

/// Where a message of the list is drawn, top and bottom, if it is drawn.
fn place_of(app: &App, cx: &mut TestAppContext, id: i64) -> Option<(f32, f32)> {
    let mut place = None;
    app.in_window(cx, |window, _| {
        place = window.try_find(("message", id as u64)).map(|row| {
            let bounds = row.bounds();
            (f32::from(bounds.top()), f32::from(bounds.bottom()))
        });
    });
    place
}

#[gpui_kit::test]
fn the_list_only_scrolls_to_show_a_message_that_is_out_of_view(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        filler: 100,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    let ids: Vec<i64> = app.read(cx, |state| {
        state.listed().iter().map(|message| message.id).collect()
    });

    // Low in the window, with room for the whole row: a click there moves nothing.
    let (clicked, before) = ids
        .iter()
        .filter_map(|id| Some((*id, place_of(&app, cx, *id)?)))
        .filter(|(_, (_, bottom))| *bottom < 700.)
        .last()
        .unwrap();
    assert!(before.0 > 500., "the row is in the lower half: {before:?}");
    app.in_window(cx, |window, cx| {
        window.click(("message", clicked as u64), cx)
    });
    assert_eq!(app.read(cx, |state| state.selected), Some(clicked));
    assert_eq!(place_of(&app, cx, clicked), Some(before));

    // The keyboard goes past the last row in view: the list follows.
    for _ in 0..20 {
        app.press(cx, &["j"]);
    }
    let selected = app.read(cx, |state| state.selected).unwrap();
    let (top, bottom) = place_of(&app, cx, selected).expect("the selected row is drawn");
    assert!(top >= 0. && bottom <= 820., "in view: {top} to {bottom}");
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

/// Settings where remote pictures wait to be asked for.
fn asking_for_pictures() -> Config {
    pictures(RemotePictures::Ask)
}

fn pictures(policy: RemotePictures) -> Config {
    let mut config = Config::default();
    config.images.remote = policy;
    config
}

#[gpui_kit::test]
fn by_default_only_colleagues_show_their_pictures_without_asking(cx: &mut TestAppContext) {
    let app = App::start(cx);
    // A newsletter, from outside.
    app.press(cx, &["j", "j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));
    let blocked = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
        Body::Ready { blocked_images, .. } => *blocked_images,
        other => panic!("the body is {other:?}"),
    });
    assert_eq!(blocked, 1, "safe by default");
}

#[gpui_kit::test]
fn always_shows_every_message_s_pictures_as_outlook_does_except_junk(cx: &mut TestAppContext) {
    let app = App::start_with(cx, pictures(RemotePictures::Always));
    app.press(cx, &["j", "j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-03"));
    let shown = |state: &AppState| match &state.opened.as_ref().unwrap().body {
        Body::Ready {
            blocked_images,
            html,
            ..
        } => (*blocked_images, html.contains("cdn.example.net/hero.jpg")),
        other => panic!("the body is {other:?}"),
    };
    assert_eq!(app.read(cx, shown), (0, true));

    // In the junk folder, pictures wait to be asked for.
    app.source.add_message(
        "junk",
        NewMessage {
            remote_id: "junk-pictures".into(),
            subject: "Offre exceptionnelle".into(),
            sender: rustlook_core::store::Recipient::new("Promo", "promo@example.net"),
            received_at: Some(NOW + 60_000),
            ..NewMessage::default()
        },
        BodyContent::Html("<p>Promo</p><img src=\"https://promo.example.net/banner.png\">".into()),
    );
    app.press(cx, &["secondary-r"]);
    cx.run_until_parked();
    app.state.update(cx, |state, cx| {
        state.open_folder_of_kind(FolderKind::Junk, cx)
    });
    cx.run_until_parked();
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("junk-pictures"));
    let (blocked, html) = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
        Body::Ready {
            blocked_images,
            html,
            ..
        } => (*blocked_images, html.clone()),
        other => panic!("the body is {other:?}"),
    });
    assert_eq!(blocked, 1);
    assert!(!html.contains("promo.example.net"), "{html}");
}

#[gpui_kit::test]
fn every_picture_of_a_signature_shows_however_deep_its_tables(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.source.add_message(
        "inbox",
        NewMessage {
            remote_id: "signed".into(),
            subject: "Signature".into(),
            sender: rustlook_core::store::Recipient::new(
                "Mary Jackson",
                "mary.jackson@example.com",
            ),
            received_at: Some(NOW + 60_000),
            ..NewMessage::default()
        },
        BodyContent::Html(
            // The shape of a real signature: each picture in a link, in a span, in a
            // paragraph, in a cell of a table four tables deep.
            r#"<p>Bonjour,</p><table><tbody><tr><td><table><tbody><tr><td><table><tbody><tr><td>
            <table><tbody><tr><td><p><span><a href="https://example.com"><img src="cid:logo@sig" width="150" height="100" style="display:block"></a></span></p></td></tr>
            <tr><td><p><span><a href="https://example.com/in"><img src="cid:in@sig" width="20" height="20" style="display:block"></a></span>
            <span><a href="https://example.com/tw"><img src="cid:tw@sig" width="20" height="20" style="display:block"></a></span></p></td></tr></tbody></table>
            </td></tr></tbody></table></td></tr></tbody></table></td></tr></tbody></table>"#
                .into(),
        ),
    );
    let picture = include_bytes!("../../rustlook-core/assets/demo/ada-lovelace.png").to_vec();
    let ids = ["logo@sig", "in@sig", "tw@sig"];
    app.source.add_attachments(
        "signed",
        ids.iter()
            .map(|id| rustlook_core::store::NewAttachment {
                remote_id: format!("file-{id}"),
                name: format!("{id}.png"),
                mime_type: "image/png".into(),
                size: picture.len() as i64,
                is_inline: true,
                content_id: Some((*id).to_owned()),
            })
            .collect(),
    );
    for id in ids {
        app.source
            .set_attachment_content(&format!("file-{id}"), picture.clone());
    }
    app.press(cx, &["secondary-r"]);
    cx.run_until_parked();
    app.press(cx, &["j"]);
    cx.run_until_parked();
    assert_eq!(app.selected(cx).as_deref(), Some("signed"));
    let shown = app.read(cx, |state| {
        state.opened.as_ref().unwrap().inline_images.len()
    });
    assert_eq!(shown, 3, "each picture of the signature is fetched");
}

#[gpui_kit::test]
fn remote_pictures_stay_blocked_until_asked_for(cx: &mut TestAppContext) {
    let app = App::start_with(cx, asking_for_pictures());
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
    let mut config = asking_for_pictures();
    config.trust_sender("example.weekly@example.com");
    let app = App::start_with(cx, config);
    app.press(cx, &["j", "j", "j"]);
    let html = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
        Body::Ready { html, .. } => html.clone(),
        other => panic!("the body is {other:?}"),
    });
    assert!(html.contains("cdn.example.net/hero.jpg"), "{html}");
}

/// A colleague's message at the top of the inbox, whose signature has a picture on the web.
fn colleague_signature(app: &App) {
    app.source.add_message(
        "inbox",
        NewMessage {
            remote_id: "colleague".into(),
            subject: "Compte rendu".into(),
            sender: rustlook_core::store::Recipient::new("Mary Jackson", "mary.jackson@example.com"),
            received_at: Some(NOW + 60_000),
            sender_internal: true,
            ..NewMessage::default()
        },
        BodyContent::Html(
            "<p>Voici le compte rendu.</p><p>Mary</p><img src=\"https://signature.example.com/logo.png\" alt=\"Logo\">".into(),
        ),
    );
}

#[gpui_kit::test]
fn a_colleague_s_signature_shows_its_pictures_unless_the_settings_say_otherwise(
    cx: &mut TestAppContext,
) {
    for (policy, shown) in [
        (RemotePictures::Organization, true),
        (RemotePictures::Always, true),
        (RemotePictures::Ask, false),
    ] {
        let trust_organization = shown;
        let app = App::start_with(cx, pictures(policy));
        colleague_signature(&app);
        app.press(cx, &["secondary-r"]);
        cx.run_until_parked();
        app.press(cx, &["j"]);
        assert_eq!(app.selected(cx).as_deref(), Some("colleague"));
        let (html, blocked) = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
            Body::Ready {
                html,
                blocked_images,
                ..
            } => (html.clone(), *blocked_images),
            other => panic!("the body is {other:?}"),
        });
        assert_eq!(
            html.contains("signature.example.com/logo.png"),
            trust_organization,
            "{html}"
        );
        assert_eq!(blocked, usize::from(!trust_organization));
    }
}

#[gpui_kit::test]
fn the_settings_change_the_pictures_at_once_and_are_saved(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);

    // The settings open from the keyboard, over the window.
    app.press(cx, &["secondary-,"]);
    let mut open = false;
    app.in_window(cx, |window, cx| {
        use gpui_kit::component::WindowExt as _;
        open = window.has_active_dialog(cx);
    });
    assert!(open, "the settings are open");
    app.press(cx, &["escape"]);

    app.press(cx, &["j", "j", "j"]);
    let blocked = |state: &AppState| match &state.opened.as_ref().unwrap().body {
        Body::Ready { blocked_images, .. } => *blocked_images,
        other => panic!("the body is {other:?}"),
    };
    assert_eq!(app.read(cx, blocked), 1);
    app.state.update(cx, |state, cx| {
        state.set_remote_pictures(RemotePictures::Always, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        app.read(cx, blocked),
        0,
        "the open message shows them at once"
    );
    assert_eq!(
        Config::load(&path).unwrap().images.remote,
        RemotePictures::Always
    );

    app.state
        .update(cx, |state, cx| state.set_close_to_tray(false, cx));
    assert!(!Config::load(&path).unwrap().general.close_to_tray);
}

#[gpui_kit::test]
fn shift_i_trusts_the_sender_for_good(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, asking_for_pictures(), mailbox);
    app.press(cx, &["j", "j", "j"]);
    let shown = |state: &AppState| match &state.opened.as_ref().unwrap().body {
        Body::Ready { blocked_images, .. } => *blocked_images == 0,
        other => panic!("the body is {other:?}"),
    };
    assert!(!app.read(cx, shown));
    app.press(cx, &["shift-i"]);
    assert!(app.read(cx, shown));
    assert!(app.read(cx, |state| {
        state
            .config()
            .is_trusted_sender("example.weekly@example.com")
    }));

    // The pictures of this sender show without asking from now on, also after a restart.
    app.press(cx, &["k", "j"]);
    assert!(app.read(cx, shown));
    let saved = Config::load(&path).unwrap();
    assert!(saved.is_trusted_sender("Example.Weekly@example.com"));
    assert!(!saved.is_trusted_sender("someone.else@example.com"));
}

#[gpui_kit::test]
fn a_refused_action_comes_back_and_is_reported(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j"]);
    // The refusal is for the archive: what opening the message reads ahead goes first.
    cx.run_until_parked();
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
            [
                "mailbox", "folders", "messages", "body", "photo", "settings", "events"
            ]
            .contains(&name),
            "{call} is not a read"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------

#[gpui_kit::test]
fn a_new_message_is_written_and_sent_from_the_keyboard_after_a_confirmation(
    cx: &mut TestAppContext,
) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    assert!(app.composing(cx));

    // The recipient completes from the people of the mailbox; Tab takes the first one.
    app.type_text(cx, "ada");
    let offered = app.compose(cx, |compose, _| compose.suggestions().to_vec());
    assert_eq!(offered[0].address, "ada.lovelace@example.com");
    app.press(cx, &["tab"]);
    assert_eq!(app.draft(cx).to[0].address, "ada.lovelace@example.com");

    // Tab walks on: Cc, the subject, the text.
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Hello");
    app.press(cx, &["tab"]);
    app.type_text(cx, "Hi **Ada**");
    let draft = app.draft(cx);
    assert_eq!(draft.subject, "Hello");
    assert_eq!(draft.body, "Hi **Ada**");
    assert!(draft.cc.is_empty());

    // Asking to send only opens the confirmation: nothing left yet.
    app.press(cx, &["secondary-enter"]);
    assert!(app.written("sent").is_empty());
    assert!(app.composing(cx));

    app.press(cx, &["enter"]);
    assert!(
        !app.composing(cx),
        "the pane closes once the message is sent"
    );
    let sent = app.written("sent");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Hello");
    assert_eq!(sent[0].to[0].address, "ada.lovelace@example.com");
    assert_eq!(
        app.source.server_body(&sent[0].remote_id),
        Some(BodyContent::Html("<p>Hi <strong>Ada</strong></p>".into()))
    );
    assert!(app.written("drafts").is_empty(), "no draft is left behind");

    // The sent items of the app show it.
    app.press(cx, &["g", "s"]);
    assert!(app.listed(cx).contains(&sent[0].remote_id));
}

#[gpui_kit::test]
fn a_message_is_not_sent_when_the_confirmation_is_declined(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Subject");
    app.press(cx, &["tab"]);
    app.type_text(cx, "Text");
    app.press(cx, &["secondary-enter", "escape"]);
    assert!(app.written("sent").is_empty());
    assert!(
        app.composing(cx),
        "the message is still there to be changed"
    );
    assert!(
        !app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );
    // And the cursor is back where it was.
    app.type_text(cx, " and more");
    assert_eq!(app.draft(cx).body, "Text and more");
}

#[gpui_kit::test]
fn a_message_without_a_recipient_is_refused_before_any_confirmation(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c", "tab", "tab"]);
    app.type_text(cx, "Hello");
    app.press(cx, &["secondary-enter"]);
    let notice = app.compose(cx, |compose, _| compose.notice().map(str::to_owned));
    assert_eq!(notice.as_deref(), Some("Add at least one recipient."));
    // Enter would confirm a dialog if there was one: there is none.
    app.press(cx, &["enter"]);
    assert!(app.composing(cx));
    assert!(
        !app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );

    // Something that is not an address is told too, and Shift+Tab walks back to say it.
    app.press(cx, &["shift-tab", "shift-tab"]);
    app.type_text(cx, "nobody at all");
    app.press(cx, &["secondary-enter"]);
    let notice = app.compose(cx, |compose, _| compose.notice().map(str::to_owned));
    assert!(
        notice
            .as_deref()
            .unwrap_or_default()
            .contains("« nobody at all » is not an address"),
        "{notice:?}"
    );
    assert!(
        !app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );
}

#[gpui_kit::test]
fn r_replies_to_the_open_message_with_the_original_quoted(cx: &mut TestAppContext) {
    let app = App::start(cx);
    // Nothing open: nothing to reply to.
    app.press(cx, &["r"]);
    assert!(!app.composing(cx));

    app.press(cx, &["j", "r"]);
    let draft = app.draft(cx);
    assert_eq!(draft.to[0].address, "grace.hopper@example.com");
    assert!(
        draft.subject.to_lowercase().starts_with("re: "),
        "{}",
        draft.subject
    );
    assert!(
        draft
            .quote
            .as_deref()
            .unwrap_or_default()
            .contains("<blockquote>")
    );

    // The cursor is in the text: typing writes the reply.
    app.type_text(cx, "Thanks Grace");
    assert_eq!(app.draft(cx).body, "Thanks Grace");
    app.press(cx, &["secondary-enter", "enter"]);
    let sent = app.written("sent");
    assert_eq!(sent.len(), 1);
    let Some(BodyContent::Html(html)) = app.source.server_body(&sent[0].remote_id) else {
        panic!("a reply is HTML");
    };
    assert!(html.starts_with("<p>Thanks Grace</p><hr>"), "{html}");
    assert!(html.contains("<b>From:</b> Grace Hopper"), "{html}");
}

#[gpui_kit::test]
fn a_and_f_reply_to_all_and_forward(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "a"]);
    let all = app.draft(cx);
    assert_eq!(all.kind, rustlook_core::compose::ComposeKind::ReplyAll);
    assert!(
        !all.to
            .iter()
            .chain(&all.cc)
            .any(|person| person.address == "demo.user@example.com"),
        "one does not write to oneself"
    );
    app.press(cx, &["escape"]);
    assert!(
        !app.composing(cx),
        "a reply nobody typed in closes without a trace"
    );
    assert!(app.written("drafts").is_empty());

    app.press(cx, &["f"]);
    let forward = app.draft(cx);
    assert_eq!(forward.kind, rustlook_core::compose::ComposeKind::Forward);
    assert_eq!(forward.recipient_count(), 0);
    assert!(forward.subject.starts_with("FW: "), "{}", forward.subject);
}

#[gpui_kit::test]
fn a_forward_shows_the_files_of_its_original_once_it_is_saved(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
    app.press(cx, &["f"]);
    app.type_text(cx, "alan.turing@example.com");
    app.press(cx, &["tab", "tab", "tab"]);
    app.type_text(cx, "For you");
    assert!(app.draft(cx).carried.is_empty(), "not saved yet");

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let carried = app.draft(cx).carried;
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0].name, "settings.png");

    app.press(cx, &["secondary-enter", "enter"]);
    let sent = app.written("sent");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].has_attachments, "the file went with the message");
}

#[gpui_kit::test]
fn a_forward_without_the_files_of_its_original_says_so_before_it_is_sent(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.source.refuse_threading();
    app.press(cx, &["j", "j", "f"]);
    app.type_text(cx, "alan.turing@example.com");
    app.press(cx, &["tab", "tab", "tab"]);
    app.type_text(cx, "For you");
    // Sent before the draft was ever saved: only the save finds out.
    app.press(cx, &["secondary-enter", "enter"]);
    assert!(app.written("sent").is_empty(), "nothing left yet");
    assert!(app.composing(cx));
    assert!(app.draft(cx).files_left_out);
    assert!(app.compose(cx, |compose, _| compose.notice().is_some()));

    // The user was told: sending again sends the same draft.
    assert_eq!(app.written("drafts").len(), 1);
    app.press(cx, &["secondary-enter", "enter"]);
    assert_eq!(app.written("sent").len(), 1);
    assert!(app.written("drafts").is_empty(), "no second draft");
}

#[gpui_kit::test]
fn escape_keeps_the_draft_which_opens_again_from_the_drafts_folder(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    app.type_text(cx, "grace.hopper@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Later");
    app.press(cx, &["tab"]);
    app.type_text(cx, "- one\n- two");
    app.press(cx, &["escape"]);
    assert!(!app.composing(cx));
    let drafts = app.written("drafts");
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].subject, "Later");

    // In the Drafts folder, Enter opens it to be written on, as it was typed.
    app.press(cx, &["g", "d"]);
    assert_eq!(app.open_folder(cx), FolderKind::Drafts);
    assert!(app.listed(cx).contains(&drafts[0].remote_id));
    let position = app
        .listed(cx)
        .iter()
        .position(|id| id == &drafts[0].remote_id)
        .unwrap();
    for _ in 0..=position {
        app.press(cx, &["j"]);
    }
    assert_eq!(app.selected(cx), Some(drafts[0].remote_id.clone()));
    app.press(cx, &["enter"]);
    let draft = app.draft(cx);
    assert_eq!(draft.subject, "Later");
    assert_eq!(draft.body, "- one\n- two");
    assert_eq!(draft.to[0].address, "grace.hopper@example.com");
    assert_eq!(
        draft.remote_id.as_deref(),
        Some(drafts[0].remote_id.as_str())
    );

    // Discarding removes it from the server too.
    app.press(cx, &["secondary-shift-d"]);
    assert!(!app.composing(cx));
    assert!(app.written("drafts").is_empty());
    assert!(!app.listed(cx).contains(&drafts[0].remote_id));
}

#[gpui_kit::test]
fn the_draft_saves_itself_a_moment_after_the_last_keystroke(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Autosave");
    assert_eq!(
        app.compose(cx, |compose, _| compose.status().clone()),
        Status::Edited
    );
    assert!(app.written("drafts").is_empty(), "not on every keystroke");

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(
        app.compose(cx, |compose, _| compose.status().clone()),
        Status::Saved
    );
    let drafts = app.written("drafts");
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].subject, "Autosave");

    // Typing on and saving again updates the same draft, and sending uses it.
    app.type_text(cx, " twice");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let drafts = app.written("drafts");
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].subject, "Autosave twice");
    app.press(cx, &["secondary-enter", "enter"]);
    assert!(app.written("drafts").is_empty());
    assert_eq!(app.written("sent").len(), 1);
}

#[gpui_kit::test]
fn files_are_attached_weighed_and_sent_with_the_message(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.pdf");
    std::fs::write(&report, vec![0u8; 4096]).unwrap();
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, "notes").unwrap();

    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.compose(cx, |compose, cx| {
        compose.add_files(
            vec![report.clone(), notes.clone(), folder.path().to_owned()],
            cx,
        )
    });
    let draft = app.draft(cx);
    let names: Vec<&str> = draft
        .attachments
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["report.pdf", "notes.txt"], "a folder is not a file");
    assert_eq!(draft.attachments_size(), 4101);
    assert!(
        app.compose(cx, |compose, _| compose.notice().is_some()),
        "the refusal is said"
    );

    // The same file twice is attached once; the last one can be removed from the keyboard.
    app.compose(cx, |compose, cx| {
        compose.add_files(vec![report.clone()], cx)
    });
    assert_eq!(app.draft(cx).attachments.len(), 2);
    app.press(cx, &["secondary-shift-backspace"]);
    assert_eq!(app.draft(cx).attachments.len(), 1);

    app.press(cx, &["secondary-enter", "enter"]);
    let sent = app.written("sent");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].has_attachments);
}

#[gpui_kit::test]
fn files_are_never_left_behind_where_they_may_not_be_sent(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        writes: Some(Writes {
            attachments: false,
            ..Writes::ALL
        }),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.pdf");
    std::fs::write(&report, vec![0u8; 512]).unwrap();
    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.compose(cx, |compose, cx| {
        compose.add_files(vec![report.clone()], cx)
    });
    app.press(cx, &["secondary-enter", "enter"]);
    assert!(
        app.written("sent").is_empty(),
        "nothing left without its file"
    );
    assert!(app.composing(cx), "the message stays on screen");
    let notice = app.compose(cx, |compose, _| compose.notice().map(str::to_owned));
    assert!(
        notice
            .as_deref()
            .is_some_and(|notice| notice.contains("files")),
        "{notice:?}"
    );
}

#[gpui_kit::test]
fn a_send_that_fails_keeps_the_message_on_screen(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Offline");
    app.source.set_offline(true);
    app.press(cx, &["secondary-enter", "enter"]);
    assert!(app.composing(cx));
    assert!(matches!(
        app.compose(cx, |compose, _| compose.status().clone()),
        Status::NotSaved(_)
    ));
    assert_eq!(app.draft(cx).subject, "Offline");

    app.source.set_offline(false);
    app.press(cx, &["secondary-enter", "enter"]);
    assert!(!app.composing(cx));
    assert_eq!(app.written("sent").len(), 1);
}

#[gpui_kit::test]
fn nothing_can_be_written_in_a_read_only_mailbox(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        read_only: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["c"]);
    assert!(!app.composing(cx));
    app.press(cx, &["j", "r"]);
    assert!(!app.composing(cx));
    app.press(cx, &["a", "f"]);
    assert!(!app.composing(cx));
}

/// Opens a message from Mary Jackson to twelve people, with Ada Lovelace in copy.
fn open_a_message_to_many(app: &App, cx: &mut TestAppContext) {
    use rustlook_core::store::Recipient;
    app.source.add_message(
        "inbox",
        NewMessage {
            remote_id: "to-many".into(),
            subject: "To many".into(),
            sender: Recipient::new("Mary Jackson", "mary.jackson@example.com"),
            to: (0..12)
                .map(|n| Recipient::new(format!("Guest {n}"), format!("guest.{n}@example.com")))
                .collect(),
            cc: vec![Recipient::new("Ada Lovelace", "ada.lovelace@example.com")],
            received_at: Some(NOW + 60_000),
            ..NewMessage::default()
        },
        BodyContent::Html("<p>Hello</p>".into()),
    );
    app.press(cx, &["secondary-r"]);
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("to-many"));
}

#[gpui_kit::test]
fn a_click_on_anyone_of_the_message_opens_their_card(cx: &mut TestAppContext) {
    let app = App::start(cx);
    open_a_message_to_many(&app, cx);
    let people = [
        ("sender".into(), "mary.jackson@example.com"),
        (("to", 1usize).into(), "guest.1@example.com"),
        (("cc", 0usize).into(), "ada.lovelace@example.com"),
    ];
    for (id, address) in people {
        let id: gpui_kit::ElementId = id;
        app.in_window(cx, |window, cx| window.click(id, cx));
        assert!(app.has_dialog(cx), "the card of {address} is open");
        app.click(cx, "person-copy");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(address));
        app.press(cx, &["escape"]);
        assert!(!app.has_dialog(cx));
    }

    // From the card, a message to that person: what it lacks first is a subject.
    app.in_window(cx, |window, cx| window.click(("to", 1usize), cx));
    app.click(cx, "person-write");
    assert!(!app.has_dialog(cx));
    app.type_text(cx, "Lunch");
    let draft = app.draft(cx);
    assert_eq!(draft.subject, "Lunch");
    let to: Vec<&str> = draft.to.iter().map(|to| to.address.as_str()).collect();
    assert_eq!(to, ["guest.1@example.com"]);
}

#[gpui_kit::test]
fn the_card_shows_what_the_directory_knows_of_a_recipient(cx: &mut TestAppContext) {
    let app = App::start(cx);
    open_a_message_to_many(&app, cx);
    let details = |app: &App| -> Vec<String> {
        app.source
            .calls()
            .into_iter()
            .filter(|call| call.starts_with("person_details "))
            .collect()
    };
    let detail_is_shown = |cx: &mut TestAppContext| {
        let mut shown = false;
        app.in_window(cx, |window, _| {
            shown = window.try_find(("person-detail", 0usize)).is_some();
        });
        shown
    };
    assert!(details(&app).is_empty(), "nobody is asked for before");

    // Offline, the card opens without them.
    let ada = ("cc", 0usize);
    app.source.set_offline(true);
    app.in_window(cx, |window, cx| window.click(ada, cx));
    assert!(app.has_dialog(cx));
    assert!(!detail_is_shown(cx));
    app.press(cx, &["escape"]);
    app.source.set_offline(false);
    app.source.clear_calls();

    // They come into the open card, and are asked for once.
    for _ in 0..2 {
        app.in_window(cx, |window, cx| window.click(ada, cx));
        app.in_window(cx, |window, cx| window.click(("person-detail", 3usize), cx));
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("+44 20 7946 0123"));
        app.press(cx, &["escape"]);
    }
    assert_eq!(details(&app), ["person_details ada.lovelace@example.com"]);

    // Someone nobody knows keeps the short card.
    app.in_window(cx, |window, cx| window.click(("to", 1usize), cx));
    assert!(app.has_dialog(cx));
    assert!(!detail_is_shown(cx));
}

#[gpui_kit::test]
fn a_long_line_of_recipients_shows_the_others_on_request(cx: &mut TestAppContext) {
    let app = App::start(cx);
    open_a_message_to_many(&app, cx);
    let last_is_shown = |cx: &mut TestAppContext| {
        let mut shown = false;
        app.in_window(cx, |window, _| {
            shown = window.try_find(("to", 11usize)).is_some();
        });
        shown
    };
    assert!(!last_is_shown(cx));
    app.in_window(cx, |window, cx| window.click(("to", 12usize), cx));
    assert!(last_is_shown(cx));
}

#[gpui_kit::test]
fn the_card_of_a_person_writes_nothing_in_a_read_only_mailbox(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        read_only: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    open_a_message_to_many(&app, cx);
    app.click(cx, "sender");
    app.click(cx, "person-write");
    assert!(!app.composing(cx));
}

// ---------------------------------------------------------------------------------------
// Search: marks and the server
// ---------------------------------------------------------------------------------------

/// A message of the mailbox that is too old to have been synced.
fn old_contract(app: &App) {
    app.source.add_message(
        "archive",
        NewMessage {
            remote_id: "old-contract".into(),
            subject: "Contrat de maintenance signé".into(),
            sender: rustlook_core::store::Recipient::new("Hélène Dupont", "helene@example.org"),
            preview: "Le contrat est signé.".into(),
            received_at: Some(NOW - 900 * 24 * 3_600_000),
            is_read: true,
            ..NewMessage::default()
        },
        BodyContent::Text("Bonjour, le contrat est signé. Hélène".into()),
    );
}

#[gpui_kit::test]
fn the_words_searched_for_are_marked_in_the_open_message(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["/"]);
    app.type_text(cx, "packag");
    assert!(!app.listed(cx).is_empty());
    app.press(cx, &["enter"]);
    let html = app.read(cx, |state| {
        match state.opened.as_ref().map(|opened| &opened.body) {
            Some(Body::Ready { html, .. }) => html.clone(),
            other => panic!("the message is not open: {other:?}"),
        }
    });
    assert!(html.contains("<mark>packag</mark>ing"), "{html}");

    // Out of the search, the same message has no mark.
    app.press(cx, &["escape", "j"]);
    let html = app.read(cx, |state| {
        match state.opened.as_ref().map(|opened| &opened.body) {
            Some(Body::Ready { html, .. }) => html.clone(),
            other => panic!("the message is not open: {other:?}"),
        }
    });
    assert!(!html.contains("<mark>"), "{html}");
}

#[gpui_kit::test]
fn people_show_their_photo_once_it_is_fetched_and_each_is_asked_for_once(cx: &mut TestAppContext) {
    let app = App::start(cx);
    assert!(app.read(cx, |state| {
        state.photo("Grace.Hopper@example.com").is_some()
    }));
    assert!(app.read(cx, |state| state.photo("build.bot@example.com").is_none()));
    let asked: Vec<String> = app
        .source
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("photo "))
        .collect();
    assert!(
        asked.contains(&"photo grace.hopper@example.com".to_owned()),
        "{asked:?}"
    );
    let unique: std::collections::HashSet<&String> = asked.iter().collect();
    assert_eq!(
        unique.len(),
        asked.len(),
        "nobody is asked for twice: {asked:?}"
    );

    // Another sync does not ask again.
    app.source.clear_calls();
    app.press(cx, &["secondary-r"]);
    cx.run_until_parked();
    assert!(
        app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("messages ")),
        "it synced: {:?}",
        app.source.calls()
    );
    assert!(
        !app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("photo ")),
        "{:?}",
        app.source.calls()
    );
}

#[gpui_kit::test]
fn the_server_is_asked_by_itself_when_the_cache_finds_little(cx: &mut TestAppContext) {
    let app = App::start(cx);
    old_contract(&app);
    app.source.clear_calls();
    app.press(cx, &["/"]);
    app.type_text(cx, "contrat");
    assert!(app.listed(cx).is_empty(), "the cache does not have it");
    assert!(
        app.source.calls().is_empty(),
        "the server is not asked at every keystroke"
    );

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(app.listed(cx), ["old-contract"]);
    assert_eq!(
        app.read(cx, |state| state
            .search
            .as_ref()
            .map(|search| search.server.clone())),
        Some(ServerSearch::Done(1))
    );
    let calls: Vec<String> = app
        .source
        .calls()
        .into_iter()
        .filter(|call| !call.starts_with("photo "))
        .collect();
    assert_eq!(calls, ["search contrat"]);

    // It opens like any message of the cache, with the word marked.
    app.press(cx, &["enter"]);
    assert_eq!(app.selected(cx).as_deref(), Some("old-contract"));
    let html = app.read(cx, |state| {
        match state.opened.as_ref().map(|opened| &opened.body) {
            Some(Body::Ready { html, .. }) => html.clone(),
            other => panic!("the message is not open: {other:?}"),
        }
    });
    assert!(html.contains("<mark>contrat</mark>"), "{html}");
}

#[gpui_kit::test]
fn enter_asks_the_server_at_once_and_a_failure_leaves_the_local_results(cx: &mut TestAppContext) {
    let app = App::start(cx);
    old_contract(&app);
    app.press(cx, &["/"]);
    app.type_text(cx, "signé");
    app.press(cx, &["enter"]);
    assert_eq!(app.listed(cx), ["old-contract"], "no need to wait");

    // A search with plenty of local results does not go to the server by itself.
    app.press(cx, &["/"]);
    app.source.clear_calls();
    app.source.set_offline(true);
    app.press(cx, &["secondary-a"]);
    app.type_text(cx, "the");
    let local = app.listed(cx);
    app.press(cx, &["enter"]);
    assert_eq!(app.listed(cx), local, "what the cache found stays");
    assert!(matches!(
        app.read(cx, |state| state
            .search
            .as_ref()
            .map(|search| search.server.clone())),
        Some(ServerSearch::Failed(_))
    ));
}

// ---------------------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------------------

#[gpui_kit::test]
fn pictures_carried_by_the_message_show_without_asking(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-02"));
    let (html, blocked) = app.read(cx, |state| match &state.opened.as_ref().unwrap().body {
        Body::Ready {
            html,
            blocked_images,
            ..
        } => (html.clone(), *blocked_images),
        other => panic!("the body is {other:?}"),
    });
    assert!(html.contains("src=\"data:image/png;base64,iVBOR"), "{html}");
    assert!(!html.contains("cid:"), "{html}");
    assert_eq!(blocked, 0, "nothing of this message comes from the web");
    // The picture of the text is not listed among the files to open.
    let files = app.read(cx, |state| {
        state
            .opened
            .as_ref()
            .unwrap()
            .attachments
            .iter()
            .filter(|file| !file.is_inline)
            .map(|file| file.name.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(files, ["settings.png"]);
}

#[gpui_kit::test]
fn p_downloads_the_attachment_and_hands_it_to_the_os(cx: &mut TestAppContext) {
    let app = App::start(cx);
    // No message, or a message without a file: nothing happens.
    app.press(cx, &["p", "j", "p"]);
    assert!(cx.update(|cx| app.workspace.read(cx).last_attachment().is_none()));

    app.press(cx, &["j", "p"]);
    let path = cx
        .update(|cx| {
            app.workspace
                .read(cx)
                .last_attachment()
                .map(|path| path.to_owned())
        })
        .expect("the attachment was opened");
    assert!(path.starts_with(app.files.path()), "{}", path.display());
    assert_eq!(path.file_name().unwrap(), "settings.png");
    assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG"));
    // It was downloaded once, on demand, and not when the message was opened.
    let downloads: Vec<String> = app
        .source
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("attachment demo-02 demo-02-a1"))
        .collect();
    assert_eq!(downloads.len(), 1);
}

// ---------------------------------------------------------------------------------------
// Conversations
// ---------------------------------------------------------------------------------------

/// Two older messages in the conversation of the first message of the inbox.
fn grow_the_release_conversation(app: &App, cx: &mut TestAppContext) {
    for (id, sender, hours_ago, read) in [
        ("thread-1", "Alan Turing", 30, true),
        ("thread-2", "Ada Lovelace", 50, false),
    ] {
        app.source.add_message(
            "inbox",
            NewMessage {
                remote_id: id.into(),
                conversation_id: Some("conversation-Release plan for 0.2".into()),
                subject: "Re: Release plan for 0.2".into(),
                sender: rustlook_core::store::Recipient::new(
                    sender,
                    format!("{}@example.com", sender.to_lowercase().replace(' ', ".")),
                ),
                preview: format!("Earlier words from {sender}"),
                received_at: Some(NOW - hours_ago * 3_600_000),
                is_read: read,
                ..NewMessage::default()
            },
            BodyContent::Text(format!("Earlier words from {sender}")),
        );
    }
    app.press(cx, &["secondary-r"]);
}

#[gpui_kit::test]
fn shift_g_shows_one_line_per_conversation_and_the_brackets_walk_inside(cx: &mut TestAppContext) {
    let app = App::start(cx);
    grow_the_release_conversation(&app, cx);
    assert_eq!(app.listed(cx).len(), 9, "one line per message");

    app.press(cx, &["shift-g"]);
    let listed = app.listed(cx);
    assert_eq!(listed.len(), 7, "one line per conversation");
    assert_eq!(
        listed[0], "demo-01",
        "the newest message stands for its conversation"
    );
    assert!(!listed.contains(&"thread-1".to_owned()) && !listed.contains(&"thread-2".to_owned()));
    let head = app.read(cx, |state| state.listed()[0].id);
    assert_eq!(
        app.read(cx, |state| state.conversation_summary(head)),
        Some((3, true))
    );

    // Opening the line opens its newest message; the brackets reach the older ones without
    // moving in the list.
    app.press(cx, &["j"]);
    let opened = |state: &AppState| {
        state
            .opened
            .as_ref()
            .map(|opened| opened.message.remote_id.clone())
    };
    assert_eq!(app.read(cx, opened).as_deref(), Some("demo-01"));
    app.press(cx, &["]"]);
    assert_eq!(app.read(cx, opened).as_deref(), Some("thread-1"));
    app.press(cx, &["]", "]"]);
    assert_eq!(
        app.read(cx, opened).as_deref(),
        Some("thread-2"),
        "it stops at the oldest"
    );
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    app.press(cx, &["[", "["]);
    assert_eq!(app.read(cx, opened).as_deref(), Some("demo-01"));

    // Back to one line per message, with the open message still selected.
    app.press(cx, &["shift-g"]);
    assert_eq!(app.listed(cx).len(), 9);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
}

#[gpui_kit::test]
fn actions_on_a_conversation_apply_to_all_its_messages_of_the_folder(cx: &mut TestAppContext) {
    let app = App::start(cx);
    grow_the_release_conversation(&app, cx);
    app.press(cx, &["shift-g", "j"]);
    // Reading the newest message left an older one unread: `u` marks the whole conversation.
    app.press(cx, &["u"]);
    for id in ["demo-01", "thread-1", "thread-2"] {
        assert!(app.source.server_message(id).unwrap().1.is_read, "{id}");
    }
    app.press(cx, &["u"]);
    for id in ["demo-01", "thread-1", "thread-2"] {
        assert!(!app.source.server_message(id).unwrap().1.is_read, "{id}");
    }

    app.press(cx, &["e"]);
    for id in ["demo-01", "thread-1", "thread-2"] {
        assert_eq!(app.source.server_message(id).unwrap().0, "archive", "{id}");
    }
    assert_eq!(app.listed(cx).len(), 6);
    assert_eq!(
        app.selected(cx).as_deref(),
        Some("demo-02"),
        "the next conversation is selected"
    );

    // The reply in the sent items is in the same conversation but another folder: it stays.
    assert_eq!(app.source.server_message("demo-08").unwrap().0, "sent");
}

#[gpui_kit::test]
fn without_grouping_an_action_touches_one_message_only(cx: &mut TestAppContext) {
    let app = App::start(cx);
    grow_the_release_conversation(&app, cx);
    app.press(cx, &["j", "e"]);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "archive");
    assert_eq!(app.source.server_message("thread-1").unwrap().0, "inbox");
    assert_eq!(app.source.server_message("thread-2").unwrap().0, "inbox");
}

#[gpui_kit::test]
fn a_mailbox_that_only_allows_marks_lets_nothing_else_through(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        writes: Some(Writes {
            marks: true,
            ..Writes::NONE
        }),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    // Reading marks the message read, and the flag can be changed.
    app.press(cx, &["j"]);
    assert!(app.source.server_message("demo-01").unwrap().1.is_read);
    app.press(cx, &["s"]);
    assert!(!app.source.server_message("demo-01").unwrap().1.is_flagged);
    // Nothing moves, and nothing can be written.
    app.press(cx, &["e", "#"]);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "inbox");
    assert_eq!(app.listed(cx).len(), 7);
    app.press(cx, &["c"]);
    assert!(!app.composing(cx));
    app.press(cx, &["r"]);
    assert!(!app.composing(cx));
}

#[gpui_kit::test]
fn with_drafts_but_not_sending_a_message_is_written_and_stays(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        writes: Some(Writes {
            drafts: true,
            ..Writes::NONE
        }),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["c"]);
    app.type_text(cx, "ada.lovelace@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "Not yet");
    app.press(cx, &["secondary-enter"]);
    assert!(
        app.compose(cx, |compose, _| compose.notice().is_some()),
        "sending is refused"
    );
    // No confirmation was offered: Enter confirms nothing.
    app.press(cx, &["enter"]);
    assert!(
        !app.source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );
    app.press(cx, &["escape"]);
    assert_eq!(app.written("drafts").len(), 1, "the draft is kept");
    assert!(app.written("sent").is_empty());
}

/// Releases that are not on GitHub.
#[derive(Default)]
struct Published {
    releases: Vec<Release>,
    /// What every file holds. Its checksum is the one of "new".
    content: &'static str,
    offline: std::sync::atomic::AtomicBool,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Source for Published {
    fn releases(&self, channel: UpdateChannel) -> anyhow::Result<Vec<Release>> {
        self.asked.lock().unwrap().push(format!("{channel:?}"));
        if self.offline.load(std::sync::atomic::Ordering::Relaxed) {
            anyhow::bail!("no network");
        }
        Ok(self.releases.clone())
    }

    fn download(
        &self,
        asset: &Asset,
        path: &std::path::Path,
        progress: &mut dyn FnMut(u64),
    ) -> anyhow::Result<()> {
        self.asked.lock().unwrap().push(asset.name.clone());
        std::fs::write(path, self.content)?;
        progress(self.content.len() as u64);
        Ok(())
    }
}

/// The running v0.2.0, a release and a nightly after it, and Rustlook installed as a single
/// file in `folder`.
fn published(folder: &std::path::Path, content: &'static str) -> (Package, Arc<Published>) {
    let release = |tag: &str, prerelease, created_at: &str| {
        let name = tag.trim_start_matches('v');
        Release {
            tag: tag.into(),
            draft: false,
            prerelease,
            created_at: created_at.parse().unwrap(),
            page: format!("https://example.com/{tag}"),
            assets: vec![Asset {
                name: format!("rustlook-{name}-windows-x64.exe"),
                url: "https://example.com/file".into(),
                size: 3,
                // printf new | sha256sum
                digest: Some(
                    "sha256:11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437"
                        .into(),
                ),
            }],
        }
    };
    let program = folder.join("rustlook.exe");
    std::fs::write(&program, "old").unwrap();
    let source = Published {
        releases: vec![
            release("nightly-20270102-0900", true, "2027-01-02T09:00:00Z"),
            release("v0.3.0", false, "2027-01-01T09:00:00Z"),
            release("v0.2.0", false, "2026-12-17T14:40:50Z"),
        ],
        content,
        ..Published::default()
    };
    (Package::WindowsExe(program), Arc::new(source))
}

impl App {
    fn start_updating(
        cx: &mut TestAppContext,
        config: Config,
        updates: (Package, Arc<Published>),
    ) -> App {
        let mailbox = Mailbox {
            updates: Some(updates),
            ..Mailbox::default()
        };
        App::start_on(cx, config, mailbox)
    }

    /// Runs the command of the updates, as the palette and the buttons do.
    fn update(&self, cx: &mut TestAppContext) {
        self.in_window(cx, |window, cx| {
            self.workspace
                .update(cx, |workspace, cx| workspace.perform("update", window, cx));
        });
    }

    fn update_status(&self, cx: &mut TestAppContext) -> UpdateStatus {
        cx.update(|cx| {
            let updates = self.state.read(cx).updates().unwrap();
            updates.read(cx).status().clone()
        })
    }

    fn notifications(&self, cx: &mut TestAppContext) -> usize {
        use gpui_kit::component::WindowExt as _;
        let mut count = 0;
        self.in_window(cx, |window, cx| count = window.notifications(cx).len());
        count
    }
}

#[gpui_kit::test]
fn an_update_is_announced_then_installed_only_when_asked(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let updates = published(folder.path(), "new");
    let source = updates.1.clone();
    let program = folder.path().join("rustlook.exe");
    let app = App::start_updating(cx, Config::default(), updates);

    let UpdateStatus::Available(offer) = app.update_status(cx) else {
        panic!("nothing is offered: {:?}", app.update_status(cx));
    };
    assert_eq!(
        offer.tag, "v0.3.0",
        "a nightly is not for the stable channel"
    );
    assert_eq!(app.notifications(cx), 1);
    assert_eq!(*source.asked.lock().unwrap(), ["Stable"]);
    assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");

    app.update(cx);
    assert_eq!(app.update_status(cx), UpdateStatus::Installed(offer));
    assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
    assert_eq!(app.notifications(cx), 1, "the next step replaces the first");

    // Starting again would lose what is being written.
    app.press(cx, &["c"]);
    assert!(app.composing(cx));
    app.update(cx);
    assert!(app.composing(cx));
    assert_eq!(app.notifications(cx), 2);
}

#[gpui_kit::test]
fn a_damaged_update_leaves_rustlook_as_it_was(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let app = App::start_updating(cx, Config::default(), published(folder.path(), "bad"));
    app.update(cx);
    let UpdateStatus::Failed { offer, .. } = app.update_status(cx) else {
        panic!("{:?}", app.update_status(cx));
    };
    let program = folder.path().join("rustlook.exe");
    assert_eq!(std::fs::read_to_string(program).unwrap(), "old");
    // The page of the release is what remains.
    assert_eq!(offer.unwrap().tag, "v0.3.0");
    app.update(cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.com/v0.3.0")
    );
}

#[gpui_kit::test]
fn an_install_rustlook_cannot_replace_leads_to_the_page(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let (_, source) = published(folder.path(), "new");
    let app = App::start_updating(cx, Config::default(), (Package::Other, source.clone()));
    app.update(cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.com/v0.3.0")
    );
    assert_eq!(
        *source.asked.lock().unwrap(),
        ["Stable"],
        "nothing downloaded"
    );
}

#[gpui_kit::test]
fn the_channel_and_the_automatic_check_are_chosen_and_saved(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let updates = published(folder.path(), "new");
    let source = updates.1.clone();
    let mut config = Config::default();
    config.updates.check = false;
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        updates: Some(updates),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, config, mailbox);
    cx.executor().advance_clock(Duration::from_secs(13 * 3600));
    cx.run_until_parked();
    assert_eq!(app.update_status(cx), UpdateStatus::Unknown);
    assert!(source.asked.lock().unwrap().is_empty(), "no request");

    app.state.update(cx, |state, cx| {
        state.set_update_channel(UpdateChannel::Nightly, cx)
    });
    cx.run_until_parked();
    assert!(matches!(
        app.update_status(cx),
        UpdateStatus::Available(offer) if offer.tag == "nightly-20270102-0900"
    ));
    let saved = || Config::load(&path).unwrap().updates;
    assert_eq!(saved().channel, UpdateChannel::Nightly);
    assert!(!saved().check);

    app.state
        .update(cx, |state, cx| state.set_update_check(true, cx));
    assert!(saved().check);
    cx.executor().advance_clock(Duration::from_secs(7 * 3600));
    cx.run_until_parked();
    assert_eq!(*source.asked.lock().unwrap(), ["Nightly", "Nightly"]);
    assert_eq!(app.notifications(cx), 1, "the same build is announced once");
    // The settings draw what the updates say.
    app.press(cx, &["secondary-,"]);
}

#[gpui_kit::test]
fn a_failed_check_is_only_told_to_who_asked(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let updates = published(folder.path(), "new");
    updates
        .1
        .offline
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let app = App::start_updating(cx, Config::default(), updates);
    assert_eq!(app.update_status(cx), UpdateStatus::Unknown);
    assert_eq!(app.notifications(cx), 0);
    app.update(cx);
    assert!(matches!(
        app.update_status(cx),
        UpdateStatus::Failed { offer: None, .. }
    ));
    assert_eq!(app.notifications(cx), 1);
}

#[gpui_kit::test]
fn a_build_that_was_not_published_says_that_it_has_no_updates(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.update(cx);
    assert_eq!(app.notifications(cx), 1);
    app.press(cx, &["secondary-,"]);
}

// ---------------------------------------------------------------------------------------
// The settings shared with Outlook on the web
// ---------------------------------------------------------------------------------------

impl App {
    /// Clicks what a screen reader calls `label`. Of several, the lowest in the window.
    fn click_label(&self, cx: &mut TestAppContext, label: &str) {
        self.click_lowest(cx, label, |_| true);
    }

    fn click_lowest(
        &self,
        cx: &mut TestAppContext,
        label: &str,
        wanted: impl Fn(&ElementSnapshot) -> bool,
    ) {
        self.in_window(cx, |window, cx| {
            let found = window.find_all_by_label(label);
            let Some(element) = found.iter().rfind(|it| it.visible() && wanted(it)) else {
                panic!("{label} is not in the window");
            };
            let at = element.bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        });
    }

    /// Opens the settings, on one of their pages. The search only leaves in the side bar
    /// those with something of that name.
    fn open_settings(&self, cx: &mut TestAppContext, page: &str) {
        self.press(cx, &["secondary-,"]);
        self.type_text(cx, page);
        let in_the_side_bar = |element: &ElementSnapshot| {
            element.bounds().right() < px(430.) && element.bounds().top() > px(100.)
        };
        self.click_lowest(cx, page, in_the_side_bar);
    }

    fn click(&self, cx: &mut TestAppContext, id: &'static str) {
        self.in_window(cx, |window, cx| window.click(id, cx));
    }

    fn is_shown(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
        let mut shown = false;
        self.in_window(cx, |window, _| shown = window.try_find(id).is_some());
        shown
    }

    fn has_dialog(&self, cx: &mut TestAppContext) -> bool {
        use gpui_kit::component::WindowExt as _;
        let mut open = false;
        self.in_window(cx, |window, cx| open = window.has_active_dialog(cx));
        open
    }

    /// Changes a setting of the mailbox and saves it.
    fn set(&self, cx: &mut TestAppContext, key: Key, value: Value) {
        self.state.update(cx, |state, cx| {
            state.edit_setting(key, value, cx);
            state.save_settings(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            self.read(cx, |state| state.outlook().saved().cloned()),
            Some(Saved::Kept)
        );
    }

    fn edits(&self, cx: &mut TestAppContext) -> usize {
        self.read(cx, |state| state.outlook().edits().len())
    }

    fn is_read_on_the_server(&self, id: &str) -> bool {
        self.source.server_message(id).unwrap().1.is_read
    }

    /// The writes of settings the server was asked for.
    fn settings_written(&self) -> Vec<String> {
        let mut calls = self.source.calls();
        calls.retain(|call| call.starts_with("change_settings"));
        calls
    }
}

#[gpui_kit::test]
fn a_setting_of_outlook_is_changed_in_the_window_and_saved_when_asked(cx: &mut TestAppContext) {
    let app = App::start(cx);
    assert!(app.read(cx, |state| state.list_look().sender_first));
    app.open_settings(cx, "Layout");
    assert!(!app.is_shown(cx, "settings-save"), "nothing to save yet");

    app.click_label(cx, "Sender above the subject");
    assert_eq!(app.edits(cx), 1);
    assert!(app.settings_written().is_empty(), "not before it is saved");
    // Changed back, there is nothing left to save.
    app.click_label(cx, "Sender above the subject");
    assert!(!app.is_shown(cx, "settings-save"));

    app.click_label(cx, "Sender above the subject");
    app.click(cx, "settings-save");
    assert_eq!(app.settings_written(), ["change_settings mail SenderFirst"]);
    assert_eq!(
        app.source.server_settings()[&Key::SenderFirst],
        Value::Toggle(false)
    );
    assert_eq!(app.edits(cx), 0);
    assert!(
        !app.read(cx, |state| state.list_look().sender_first),
        "the message list follows"
    );
}

#[gpui_kit::test]
fn the_settings_show_what_was_changed_in_outlook_since(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.source
        .set_settings([(Key::Density, Value::Choice("compact"))]);
    assert_eq!(
        app.read(cx, |state| state.list_look().density),
        Density::Full
    );
    let id = app.read(cx, |state| state.listed()[0].id);
    let height = |place: Option<(f32, f32)>| place.map(|(top, bottom)| bottom - top).unwrap();
    let roomy = height(place_of(&app, cx, id));
    app.press(cx, &["secondary-,"]);
    assert_eq!(
        app.read(cx, |state| state.list_look().density),
        Density::Compact
    );
    app.press(cx, &["escape"]);
    assert!(!app.has_dialog(cx));
    assert!(
        height(place_of(&app, cx, id)) < roomy,
        "the lines are lower"
    );
}

#[gpui_kit::test]
fn closing_the_settings_over_unsaved_changes_asks_first(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.open_settings(cx, "Layout");
    app.click_label(cx, "Group by date");
    app.press(cx, &["escape"]);
    assert!(app.has_dialog(cx));
    assert_eq!(app.edits(cx), 1);

    // Declined: the settings are still there, with the change.
    app.press(cx, &["escape"]);
    assert!(app.is_shown(cx, "settings-save"));
    assert_eq!(app.edits(cx), 1);

    app.press(cx, &["escape"]);
    app.click_label(cx, "Leave");
    assert!(!app.has_dialog(cx), "both windows are closed");
    assert_eq!(app.edits(cx), 0);
    assert!(app.settings_written().is_empty());
}

#[gpui_kit::test]
fn automatic_replies_are_only_turned_on_after_a_confirmation(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.open_settings(cx, "Automatic replies");
    app.state.update(cx, |state, cx| {
        state.edit_setting(Key::ReplyState, Value::Choice("on"), cx)
    });
    app.click(cx, "settings-save");
    assert!(app.settings_written().is_empty(), "it asks first");
    app.click_label(cx, "Turn on and save");
    assert_eq!(
        app.source.server_settings()[&Key::ReplyState],
        Value::Choice("on")
    );

    // Turning them off writes to nobody: nothing to confirm.
    app.state.update(cx, |state, cx| {
        state.edit_setting(Key::ReplyState, Value::Choice("off"), cx)
    });
    app.click(cx, "settings-save");
    assert_eq!(
        app.source.server_settings()[&Key::ReplyState],
        Value::Choice("off")
    );
}

#[gpui_kit::test]
fn a_refused_save_keeps_the_changes_and_says_why(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.open_settings(cx, "Layout");
    app.click_label(cx, "Group by date");
    app.source.refuse_next("not allowed here");
    app.click(cx, "settings-save");
    let saved = app.read(cx, |state| state.outlook().saved().cloned());
    assert!(
        matches!(&saved, Some(Saved::Failed(reason)) if reason.contains("not allowed here")),
        "{saved:?}"
    );
    assert_eq!(app.edits(cx), 1);
    app.click(cx, "settings-save");
    assert_eq!(
        app.source.server_settings()[&Key::DateHeaders],
        Value::Toggle(false)
    );
}

#[gpui_kit::test]
fn where_settings_may_not_be_changed_they_are_only_shown(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        writes: Some(Writes {
            settings: false,
            replies: false,
            ..Writes::ALL
        }),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.open_settings(cx, "Layout");
    app.click_label(cx, "Sender above the subject");
    app.state.update(cx, |state, cx| {
        state.edit_setting(Key::ReplyState, Value::Choice("on"), cx)
    });
    assert_eq!(app.edits(cx), 0);
    assert!(!app.is_shown(cx, "settings-save"));
    assert!(app.settings_written().is_empty());
}

#[gpui_kit::test]
fn a_right_taken_away_in_the_settings_applies_at_once(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.open_settings(cx, "What Rustlook may do");
    app.click_label(cx, "Move, archive and delete");
    app.press(cx, &["escape", "j", "e"]);
    assert_eq!(app.listed(cx).len(), 7, "nothing was archived");
    assert!(!Config::load(&path).unwrap().mailbox.allows(Write::Moves));

    app.open_settings(cx, "What Rustlook may do");
    app.click_label(cx, "Move, archive and delete");
    app.press(cx, &["escape", "e"]);
    assert_eq!(app.listed(cx).len(), 6);
}

#[gpui_kit::test]
fn a_message_is_marked_as_read_when_the_settings_of_outlook_say(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.set(cx, Key::MarkAsReadDelay, Value::Number(5));
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert!(!app.is_read_on_the_server("demo-01"));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(app.is_read_on_the_server("demo-01"));

    // Marked as unread by hand, it stays so while it is open.
    app.press(cx, &["u"]);
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert!(!app.is_read_on_the_server("demo-01"));
}

#[gpui_kit::test]
fn a_message_can_be_marked_as_read_when_it_is_left_or_never(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.set(cx, Key::MarkAsRead, Value::Choice("on_leaving"));
    app.press(cx, &["j"]);
    assert!(!app.is_read_on_the_server("demo-01"));
    app.press(cx, &["j"]);
    assert!(app.is_read_on_the_server("demo-01"));

    app.set(cx, Key::MarkAsRead, Value::Choice("never"));
    app.press(cx, &["k", "u"]);
    assert!(!app.is_read_on_the_server("demo-01"));
    app.press(cx, &["j", "k", "j"]);
    assert!(!app.is_read_on_the_server("demo-01"));
}

#[gpui_kit::test]
fn what_is_open_after_a_removal_follows_the_settings_of_outlook(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["j", "j", "j"]);
    let before = app.listed(cx);
    app.press(cx, &["e"]);
    assert_eq!(app.selected(cx).as_ref(), Some(&before[3]), "the next one");

    app.set(cx, Key::AfterRemoval, Value::Choice("previous"));
    app.press(cx, &["e"]);
    assert_eq!(app.selected(cx).as_ref(), Some(&before[1]));

    app.set(cx, Key::AfterRemoval, Value::Choice("list"));
    app.press(cx, &["e"]);
    assert_eq!(app.selected(cx), None);
    assert!(app.read(cx, |state| state.opened.is_none()));
}

#[gpui_kit::test]
fn the_bcc_field_shows_from_the_start_when_outlook_shows_it(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.press(cx, &["c"]);
    // The button that adds the field is there as long as the field is not.
    assert!(app.is_shown(cx, "show-bcc"));
    app.press(cx, &["escape"]);
    app.set(cx, Key::AlwaysShowBcc, Value::Toggle(true));
    app.press(cx, &["c"]);
    assert!(app.composing(cx) && !app.is_shown(cx, "show-bcc"));
}

#[gpui_kit::test]
fn a_key_changed_in_the_settings_is_saved_once_it_is_one(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.open_settings(cx, "Keys");
    app.click_label(cx, "Next message");
    app.type_text(cx, "ctrl-");
    assert!(app.read(cx, |state| state.config().keys.is_empty()));
    app.type_text(cx, "n");
    let saved = Config::load(&path).unwrap();
    assert_eq!(
        saved.keys.values().collect::<Vec<_>>(),
        ["ctrl-n"],
        "{:?}",
        saved.keys
    );
}

#[gpui_kit::test]
fn the_browser_goes_back_to_automatic_from_its_menu(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let mut config = Config::default();
    config.engine.kind = EngineKind::Chromium;
    config.engine.browser_path = Some(folder.path().join("A browser whose name is rather long"));
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, config, mailbox);
    // Its name and its path are long, and it is missing: all of it still fits.
    walk_the_settings(&app, cx, &["Connection"]);
    app.open_settings(cx, "Connection");
    // The browser of the settings shows even though it is not among the installed ones.
    app.click_label(
        cx,
        "Browser used by Rustlook: A browser whose name is rather long",
    );
    // The menu opens on its first choice.
    app.press(cx, &["down", "enter"]);
    let saved = Config::load(&path).unwrap();
    assert_eq!(saved.engine, Engine::default());
}

/// Where the frame around the settings of a page ends, in a window as wide as in the tests.
const FRAME: gpui_kit::Pixels = px(1129.);

/// Opens each page of the settings, and checks that what is on it fits.
fn walk_the_settings(app: &App, cx: &mut TestAppContext, pages: &[&str]) {
    for page in pages {
        app.open_settings(cx, page);
        assert!(app.has_dialog(cx), "{page}");
        app.in_window(cx, |window, _| {
            let settings = gpui_kit::ElementId::from("settings");
            let mut elements = window.elements();
            elements.retain(|element| element.path().contains(&settings));
            assert!(!elements.is_empty(), "{page}");
            for element in elements {
                assert!(
                    element.bounds().right() < FRAME,
                    "{page}: {:?} goes out of its frame: {:?} {:?}",
                    element.label(),
                    element.bounds(),
                    element.path()
                );
            }
        });
        app.press(cx, &["escape"]);
        assert!(!app.has_dialog(cx), "{page}");
    }
}

#[gpui_kit::test]
fn every_page_of_the_settings_fits_in_english(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mailbox = Mailbox {
        agents_home: Some(home.path().into()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    walk_the_settings(
        &app,
        cx,
        &[
            "Appearance",
            "Reading",
            "New mail alerts",
            "What Rustlook may do",
            "AI agents",
            "Synchronization",
            "Connection",
            "Keys",
            "Updates",
            "Notifications",
            "Accessibility and keys",
            "More general settings",
            "Layout",
            "Compose and reply",
            "Message handling",
            "Junk email",
            "Automatic replies",
            "More mail settings",
            "View",
            "Work hours and location",
            "Events and invitations",
            "Weather",
            "More calendar settings",
            "People and sharing",
        ],
    );
}

#[gpui_kit::test]
fn every_page_of_the_settings_fits_in_french(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mailbox = Mailbox {
        french: true,
        agents_home: Some(home.path().into()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    walk_the_settings(
        &app,
        cx,
        &[
            "Apparence",
            "Lecture",
            "Alertes de nouveau courrier",
            "Ce que Rustlook peut faire",
            "Agents IA",
            "Synchronisation",
            "Connexion",
            "Touches",
            "Mises à jour",
            "Notifications",
            "Accessibilité et clavier",
            "Autres réglages généraux",
            "Disposition",
            "Composer et répondre",
            "Gestion des messages",
            "Courrier indésirable",
            "Réponses automatiques",
            "Autres réglages du courrier",
            "Affichage",
            "Horaires et lieu de travail",
            "Événements et invitations",
            "Météo",
            "Autres réglages du calendrier",
            "Contacts et partage",
        ],
    );
}

// ---------------------------------------------------------------------------------------
// AI agents
// ---------------------------------------------------------------------------------------

/// A client of the MCP server, as small as one can be.
struct McpClient {
    http: ureq::Agent,
    url: String,
    token: String,
    session: Option<String>,
}

impl McpClient {
    fn post(&mut self, message: &serde_json::Value) -> String {
        let mut request = self
            .http
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        let mut answer = request.send(message.to_string()).unwrap();
        if let Some(session) = answer.headers().get("mcp-session-id") {
            self.session = Some(session.to_str().unwrap().to_owned());
        }
        answer.body_mut().read_to_string().unwrap()
    }

    fn connect(url: String, token: String) -> Self {
        let mut client = McpClient {
            http: ureq::Agent::new_with_defaults(),
            url,
            token,
            session: None,
        };
        client.post(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0" },
            },
        }));
        client.post(&serde_json::json!({
            "jsonrpc": "2.0", "method": "notifications/initialized",
        }));
        client
    }

    fn call(&mut self, tool: &str, arguments: serde_json::Value) -> String {
        self.post(&serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": tool, "arguments": arguments },
        }))
    }
}

/// A port nobody listens on.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

impl App {
    /// Lets the work on other threads go on until `done`.
    fn wait_for(&self, cx: &mut TestAppContext, done: impl Fn(&AppState) -> bool) {
        for _ in 0..1000 {
            cx.run_until_parked();
            if self.read(cx, &done) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it did not happen");
    }

    fn agent(&self, cx: &mut TestAppContext) -> McpClient {
        self.wait_for(cx, |state| {
            matches!(state.server_status(), ServerStatus::Running(_))
        });
        let status = self.read(cx, |state| state.server_status().clone());
        let ServerStatus::Running(endpoint) = status else {
            unreachable!("it was just checked");
        };
        McpClient::connect(endpoint.url, endpoint.token)
    }
}

#[gpui_kit::test]
fn agents_get_in_only_once_allowed_and_each_right_is_given_on_its_own(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let settings = home.path().join(".claude.json");
    std::fs::write(&settings, r#"{ "theme": "dark" }"#).unwrap();
    let path = home.path().join("config.toml");
    let mut config = Config::default();
    config.mcp.port = free_port();
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        agents_home: Some(home.path().into()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, config, mailbox);
    assert_eq!(
        app.read(cx, |state| state.server_status().clone()),
        ServerStatus::Off
    );

    app.open_settings(cx, "AI agents");
    app.click_label(cx, "Let AI agents reach your mailboxes");
    let mut agent = app.agent(cx);
    let saved = Config::load(&path).unwrap().mcp;
    assert!(saved.enabled && !saved.all_folders && saved.folders.is_empty());
    assert!(!saved.drafts && !saved.send && !saved.moves && !saved.deletes);
    let seen = agent.call("list_folders", serde_json::json!({}));
    assert!(!seen.contains("Inbox"), "{seen}");

    app.click_label(cx, "All folders, later ones included");
    let seen = agent.call("list_folders", serde_json::json!({}));
    assert!(seen.contains("Inbox"), "{seen}");

    // Moving does not come with deleting.
    app.state.update(cx, |state, cx| {
        state.change_agent_access(|mcp| mcp.moves = true, cx);
    });
    let (id, archive) = app.read(cx, |state| {
        let archive = state.folder_of_kind(FolderKind::Archive).unwrap().id;
        (state.messages[0].id, archive)
    });
    let refused = agent.call(
        "delete_messages",
        serde_json::json!({ "message_ids": [id] }),
    );
    assert!(refused.contains("did not allow agents"), "{refused}");
    agent.call(
        "move_messages",
        serde_json::json!({ "message_ids": [id], "folder_id": archive }),
    );
    // The window shows it, tells the user, and the server follows.
    app.wait_for(cx, |state| state.messages.len() == 6);
    app.wait_for(cx, |state| state.pending_actions == 0);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "archive");
    assert_eq!(app.notifications(cx), 1);

    // With the window closed, what was done waits for the next one.
    app.state.update(cx, |state, cx| {
        state.change_agent_access(|mcp| mcp.deletes = true, cx);
    });
    cx.update_window(app.window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let ids = app.read(cx, |state| [state.messages[0].id, state.messages[1].id]);
    for id in ids {
        agent.call(
            "delete_messages",
            serde_json::json!({ "message_ids": [id] }),
        );
    }
    app.wait_for(cx, |state| state.messages.len() == 4);
    let mailboxes = app.mailboxes.clone();
    let window = cx.open_window(size(px(1280.), px(820.)), move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(mailboxes, window, cx));
        Root::new(workspace, window, cx)
    });
    cx.run_until_parked();
    let told = cx
        .update_window(window.into(), |_, window, cx| {
            use gpui_kit::component::WindowExt as _;
            window.notifications(cx).len()
        })
        .unwrap();
    assert_eq!(told, 1, "the two deletions are told together");

    // Set up in Claude Code, beside what is there.
    app.state.update(cx, |state, cx| {
        state.install_client(rustlook_mcp::install::Client::ClaudeCode, cx);
    });
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(written.contains(&agent.token) && written.contains("\"theme\""));

    app.state.update(cx, |state, cx| {
        state.change_agent_access(|mcp| mcp.enabled = false, cx)
    });
    app.wait_for(cx, |state| *state.server_status() == ServerStatus::Off);
    app.state.update(cx, |state, _| state.disconnect());
}

/// A stand-in for Claude Code, which prints what `script` does.
#[cfg(unix)]
fn fake_claude(home: &std::path::Path, script: &str) {
    let program = home.join("bin/claude");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    let text = home.join("claude.sh");
    std::fs::write(&text, format!("#!/bin/sh\n{script}\n")).unwrap();
    // Written by another process: Linux refuses to run a file that is still open for writing,
    // which it is in a program another test starts at that moment.
    let installed = std::process::Command::new("install")
        .args(["-m", "755"])
        .args([&text, &program])
        .status()
        .unwrap();
    assert!(installed.success());
}

#[cfg(unix)]
#[gpui_kit::test]
fn w_has_an_agent_write_a_reply_that_opens_as_a_draft(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    fake_claude(
        home.path(),
        "grep 'What I want the reply to say' | sed 's/.*say: /Written: /'",
    );
    let mailbox = Mailbox {
        agents_home: Some(home.path().into()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["w"]);
    assert!(!app.has_dialog(cx), "no message is open");
    app.press(cx, &["j", "w"]);
    assert!(app.has_dialog(cx));
    app.type_text(cx, "yes, on Friday");
    app.press(cx, &["enter"]);
    assert!(!app.has_dialog(cx));
    app.wait_for(cx, |state| state.agent_reply().is_none());
    let draft = app.draft(cx);
    assert_eq!(draft.body, "Written: yes, on Friday");
    assert_eq!(draft.subject, "RE: Release plan for 0.2");
    assert!(draft.quote.unwrap().contains("keyboard shortcuts"));

    // It is kept like anything the user types, and nothing is sent.
    app.press(cx, &["escape"]);
    assert!(!app.composing(cx));
    assert_eq!(app.written("drafts").len(), 1);
    assert!(app.written("sent").is_empty());
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_reply_written_while_the_user_is_elsewhere_waits_for_them(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let moved_on = home.path().join("moved-on");
    fake_claude(
        home.path(),
        &format!(
            "cat >/dev/null; until [ -e '{}' ]; do sleep 0.05; done; echo Done",
            moved_on.display()
        ),
    );
    let mailbox = Mailbox {
        agents_home: Some(home.path().into()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["j", "w", "enter", "j"]);
    std::fs::write(&moved_on, "").unwrap();
    app.wait_for(cx, |state| {
        matches!(
            state.agent_reply(),
            Some(rustlook_ui::state::AgentReply::Written { .. })
        )
    });
    assert!(!app.composing(cx));
    app.click(cx, "status-agent-open");
    let draft = app.draft(cx);
    assert_eq!(draft.body, "Done");
    assert_eq!(draft.subject, "RE: Release plan for 0.2");
    app.press(cx, &["escape"]);

    // One that is stopped, or fails, leaves nothing behind.
    fake_claude(home.path(), "sleep 60");
    app.press(cx, &["w", "enter"]);
    app.click(cx, "status-agent-stop");
    assert!(app.read(cx, |state| state.agent_reply().is_none()));
    fake_claude(home.path(), "echo 'Not signed in' >&2; exit 1");
    app.press(cx, &["w", "enter"]);
    app.wait_for(cx, |state| state.agent_reply().is_none());
    assert!(!app.composing(cx));
    assert_eq!(app.notifications(cx), 1);
}

// ---------------------------------------------------------------------------------------
// Several mailboxes
// ---------------------------------------------------------------------------------------

/// Gives the window more mailboxes, each on the "server" that is staged for it.
#[derive(Default)]
struct MoreMailboxes {
    staged: RefCell<Vec<Arc<DemoSource>>>,
    opened: std::cell::Cell<u32>,
    /// The mailboxes removed for good, and whether each still had a connection to close.
    deleted: RefCell<Vec<(u32, bool)>>,
    /// The home and the access of the agents that work with the first mailbox.
    agents: RefCell<Option<(std::path::PathBuf, Arc<rustlook_mcp::Hub>)>>,
}

impl MoreMailboxes {
    /// One more mailbox can be added: the one of `source`, where nobody is signed in yet.
    fn stage(&self, source: DemoSource) -> Arc<DemoSource> {
        source.set_signed_out(true);
        let source = Arc::new(source);
        self.staged.borrow_mut().push(source.clone());
        source
    }
}

impl Host for MoreMailboxes {
    fn open(
        &self,
        config: &Config,
        cx: &mut gpui_kit::App,
    ) -> Result<(u32, Entity<AppState>), String> {
        let source = self.staged.borrow_mut().pop().ok_or("no room")?;
        self.opened.set(self.opened.get() + 1);
        let store = Arc::new(Store::open_in_memory().unwrap());
        let engine = MailEngine::new(store, source.clone(), SyncOptions::default());
        let config = config.clone();
        let number = 1 + self.opened.get();
        let agents = self.agents.borrow().clone();
        let state = cx.new(|cx| {
            let state = AppState::new(engine, config, true)
                .with_session(source)
                .with_clock(clock());
            match agents {
                Some((home, hub)) => {
                    let folder = home.join("rustlook");
                    let programs = Vec::new();
                    state.with_agents_beside(number, hub, Machine { home, programs }, folder, cx)
                }
                None => state,
            }
        });
        Ok((number, state))
    }

    fn mark_removed(&self, number: u32) -> Result<(), String> {
        assert_ne!(number, 1, "the first mailbox is never removed");
        Ok(())
    }

    fn delete(&self, number: u32, session: Option<Arc<dyn rustlook_core::source::Session>>) {
        self.deleted.borrow_mut().push((number, session.is_some()));
    }
}

impl App {
    /// The app with a second mailbox added from the window, which now shows it.
    fn start_with_two(
        cx: &mut TestAppContext,
        config_path: Option<std::path::PathBuf>,
    ) -> (App, Rc<MoreMailboxes>, Arc<DemoSource>) {
        let host = Rc::new(MoreMailboxes::default());
        let second = host.stage(DemoSource::second(NOW));
        let mailbox = Mailbox {
            host: Some(host.clone()),
            config_path,
            ..Mailbox::default()
        };
        let app = App::start_on(cx, Config::default(), mailbox);
        app.click(cx, "add-mailbox");
        (app, host, second)
    }

    /// The mailbox the window shows.
    fn shown(&self, cx: &mut TestAppContext) -> Entity<AppState> {
        cx.update(|cx| {
            let shown = self.mailboxes.read(cx).shown().clone();
            assert!(*self.workspace.read(cx).state() == shown);
            shown
        })
    }

    fn shown_address(&self, cx: &mut TestAppContext) -> Option<String> {
        let shown = self.shown(cx);
        cx.update(|cx| {
            let account = shown.read(cx).account.as_ref();
            account.map(|account| account.address.clone())
        })
    }
}

const FIRST: &str = "demo.user@example.com";
const SECOND: &str = "demo.user@example.org";

#[gpui_kit::test]
fn one_mailbox_alone_shows_no_list_and_a_second_one_is_signed_in_to(cx: &mut TestAppContext) {
    let app = App::start(cx);
    assert!(!app.is_shown(cx, "add-mailbox"), "there is no room for one");
    drop(app);

    let (app, _, second) = App::start_with_two(cx, None);
    assert_eq!(app.shown_address(cx).as_deref(), Some(SECOND));
    assert!(second.calls().contains(&"sign_in".to_owned()));
    let shown = app.shown(cx);
    let (listed, unread) = cx.update(|cx| {
        let state = shown.read(cx);
        let inbox = state.folder_of_kind(FolderKind::Inbox).unwrap();
        (state.listed().len(), inbox.unread_count)
    });
    assert_eq!((listed, unread), (2, 2));
    assert_eq!(app.listed(cx).len(), 7, "the first one is as it was");
}

#[gpui_kit::test]
fn each_mailbox_is_found_again_as_it_was_left(cx: &mut TestAppContext) {
    let (app, _, second) = App::start_with_two(cx, None);
    app.press(cx, &["j"]);
    assert!(second.server_message("studio-01").unwrap().1.is_read);
    app.press(cx, &["g", "m"]);
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert_eq!(app.selected(cx), None);

    // The keys act on the mailbox that is shown, and on no other.
    app.press(cx, &["j", "e"]);
    assert_eq!(app.source.server_message("demo-01").unwrap().0, "archive");
    assert_eq!(
        second.server_message("studio-01").unwrap().0,
        "studio-inbox"
    );
    app.press(cx, &["/"]);
    app.type_text(cx, "keyboard");
    app.press(cx, &["enter"]);
    let searched = |state: &AppState| state.search.as_ref().map(|search| search.text.clone());
    assert_eq!(app.read(cx, searched).as_deref(), Some("keyboard"));

    app.in_window(cx, |window, cx| window.click(("mailbox", 1usize), cx));
    let shown = app.shown(cx);
    let (selected, search) = cx.update(|cx| {
        let state = shown.read(cx);
        let opened = state.opened.as_ref().unwrap();
        (opened.message.remote_id.clone(), searched(state))
    });
    assert_eq!((selected.as_str(), search), ("studio-01", None));

    // The search of the first one is there again, and Escape leaves it.
    app.press(cx, &["g", "m"]);
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert_eq!(app.read(cx, searched).as_deref(), Some("keyboard"));
    app.press(cx, &["escape"]);
    assert_eq!(app.read(cx, searched), None);
}

#[gpui_kit::test]
fn a_message_is_saved_and_sent_from_the_mailbox_it_was_written_in(cx: &mut TestAppContext) {
    let (app, _, second) = App::start_with_two(cx, None);
    let drafts = |source: &DemoSource, folder: &str| {
        let ids = source.server_folder(folder);
        ids.iter().filter(|id| id.starts_with("draft-")).count()
    };
    app.press(cx, &["c"]);
    assert!(app.is_shown(cx, "compose-from"), "it says who writes");
    app.type_text(cx, "grace.hopper@example.com");
    app.press(cx, &["tab", "tab"]);
    app.type_text(cx, "From the studio");

    // Another mailbox is asked for: the message is saved first, where it belongs.
    app.in_window(cx, |window, cx| window.click(("mailbox", 0usize), cx));
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert!(!app.composing(cx));
    assert_eq!(drafts(&second, "studio-drafts"), 1);
    assert_eq!(drafts(&app.source, "drafts"), 0);

    // One that cannot be saved keeps the window on its mailbox.
    app.press(cx, &["c"]);
    app.type_text(cx, "grace.hopper@example.com");
    app.source.set_offline(true);
    app.in_window(cx, |window, cx| window.click(("mailbox", 1usize), cx));
    assert!(app.composing(cx));
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    app.source.set_offline(false);
    app.press(cx, &["secondary-enter"]);
    assert!(app.has_dialog(cx));
    app.press(cx, &["enter"]);
    assert_eq!(app.written("sent").len(), 1);
    assert_eq!(drafts(&second, "studio-sent"), 0);
}

#[gpui_kit::test]
fn a_setting_changed_from_one_mailbox_holds_for_all(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let (app, ..) = App::start_with_two(cx, Some(path.clone()));
    let second = app.shown(cx);
    app.state.update(cx, |state, cx| {
        state.allow_write(Write::Moves, false, cx);
    });
    cx.run_until_parked();
    let may = |state: &AppState| state.may(rustlook_core::source::WriteKind::Moves);
    assert!(!cx.update(|cx| may(second.read(cx))));

    // The next change from the second one does not bring the old settings back.
    second.update(cx, |state, cx| {
        state.set_remote_pictures(RemotePictures::Ask, cx);
    });
    cx.run_until_parked();
    app.state
        .update(cx, |state, cx| state.set_close_to_tray(false, cx));
    let saved = Config::load(&path).unwrap();
    assert_eq!(saved.images.remote, RemotePictures::Ask);
    assert!(!saved.mailbox.allows(Write::Moves));
    assert!(!saved.general.close_to_tray);
}

#[gpui_kit::test]
fn a_mailbox_is_removed_after_a_confirmation_and_the_first_one_never(cx: &mut TestAppContext) {
    let (app, host, _) = App::start_with_two(cx, None);
    app.click(cx, "remove-mailbox");
    assert!(app.has_dialog(cx));
    app.press(cx, &["escape"]);
    assert_eq!(app.shown_address(cx).as_deref(), Some(SECOND));
    assert!(host.deleted.borrow().is_empty());

    app.click(cx, "remove-mailbox");
    app.press(cx, &["enter"]);
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert_eq!(*host.deleted.borrow(), [(2, true)]);
    assert!(!cx.update(|cx| app.mailboxes.read(cx).several()));

    app.in_window(cx, |window, cx| {
        app.workspace.update(cx, |workspace, cx| {
            workspace.perform("remove_mailbox", window, cx);
        });
    });
    assert!(!app.has_dialog(cx));
    assert_eq!(host.deleted.borrow().len(), 1);
    app.press(cx, &["j"]);
    assert_eq!(app.selected(cx).as_deref(), Some("demo-01"));
}

#[gpui_kit::test]
fn a_mailbox_that_is_already_there_is_not_added_twice(cx: &mut TestAppContext) {
    let (app, host, _) = App::start_with_two(cx, None);
    app.press(cx, &["g", "m"]);
    host.stage(DemoSource::second(NOW));
    app.click(cx, "add-mailbox");
    assert_eq!(
        app.shown_address(cx).as_deref(),
        Some(SECOND),
        "the one that was there is shown"
    );
    assert_eq!(cx.update(|cx| app.mailboxes.read(cx).states().count()), 2);
    assert_eq!(*host.deleted.borrow(), [(3, true)]);
    assert_eq!(app.notifications(cx), 1);
}

#[gpui_kit::test]
fn an_addition_can_be_given_up_before_the_sign_in(cx: &mut TestAppContext) {
    let host = Rc::new(MoreMailboxes::default());
    let mailbox = Mailbox {
        host: Some(host.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    host.stage(DemoSource::second(NOW)).set_offline(true);
    app.click(cx, "add-mailbox");
    let shown = app.shown(cx);
    // The sign-in window was closed: the new mailbox waits for its user.
    shown.update(cx, |state, cx| {
        state.activity = Activity::SignInRequired;
        cx.notify();
    });
    app.click(cx, "give-up-mailbox");
    assert!(!app.has_dialog(cx), "there is nothing to lose");
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert_eq!(host.deleted.borrow().len(), 1);
}

#[gpui_kit::test]
fn somebody_else_signing_in_leaves_the_mailbox_alone(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        with_session: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    assert_eq!(app.listed(cx).len(), 7);
    app.source.set_signed_out(true);
    app.press(cx, &["secondary-r"]);
    assert_eq!(
        app.read(cx, |state| state.activity.clone()),
        Activity::SignInRequired
    );

    app.source.turn_into(DemoSource::second(NOW));
    app.click(cx, "status-sign-in");
    assert_eq!(
        app.read(cx, |state| state.activity.clone()),
        Activity::OtherMailbox(SECOND.to_owned())
    );
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    assert_eq!(app.listed(cx).len(), 7, "nothing was mixed");
    let calls = app.source.calls();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("forget"),
        "{calls:?}"
    );

    // The right account this time.
    app.source.turn_into(DemoSource::sample(NOW, 0));
    app.click(cx, "status-sign-in");
    assert_eq!(app.read(cx, |state| state.activity.clone()), Activity::Idle);
}

#[gpui_kit::test]
fn agents_reach_another_mailbox_once_the_user_picks_it(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("config.toml");
    let mut config = Config::default();
    config.mcp.port = free_port();
    config.mcp.enabled = true;
    config.mcp.all_folders = true;
    config.mcp.deletes = true;
    let host = Rc::new(MoreMailboxes::default());
    let second = host.stage(DemoSource::second(NOW));
    let mailbox = Mailbox {
        config_path: Some(path.clone()),
        agents_home: Some(home.path().into()),
        host: Some(host.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, config, mailbox);
    let mut agent = app.agent(cx);
    let hub = app.read(cx, |state| state.agent_hub().unwrap());
    *host.agents.borrow_mut() = Some((home.path().into(), hub));
    app.click(cx, "add-mailbox");
    assert_eq!(app.shown_address(cx).as_deref(), Some(SECOND));
    let list = |agent: &mut McpClient| agent.call("list_folders", serde_json::json!({}));
    let seen = list(&mut agent);
    assert!(seen.contains(FIRST) && !seen.contains(SECOND), "{seen}");

    // From the settings of any mailbox.
    app.open_settings(cx, "AI agents");
    app.click_label(cx, SECOND);
    assert_eq!(Config::load(&path).unwrap().mcp.mailboxes, [1, 2]);
    let seen = list(&mut agent);
    assert!(seen.contains(FIRST) && seen.contains(SECOND), "{seen}");
    app.press(cx, &["escape"]);

    // What is done in a mailbox the window does not show reaches its server, and is told.
    let shown = app.shown(cx);
    let row = cx.update(|cx| shown.read(cx).listed()[0].id);
    app.press(cx, &["g", "m"]);
    assert_eq!(app.shown_address(cx).as_deref(), Some(FIRST));
    let id = 1_000_000_000 + row;
    agent.call(
        "delete_messages",
        serde_json::json!({ "message_ids": [id] }),
    );
    for _ in 0..1000 {
        cx.run_until_parked();
        if second.server_message("studio-01").unwrap().0 != "studio-inbox" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(
        second.server_message("studio-01").unwrap().0,
        "studio-inbox"
    );
    assert_eq!(app.listed(cx).len(), 7, "the other one is as it was");
    assert_eq!(app.notifications(cx), 1);

    // Once removed, it is not left open to the next one that gets its number.
    app.press(cx, &["g", "m"]);
    app.click(cx, "remove-mailbox");
    app.press(cx, &["enter"]);
    assert_eq!(host.deleted.borrow().len(), 1);
    assert_eq!(Config::load(&path).unwrap().mcp.mailboxes, [1]);
    let seen = list(&mut agent);
    assert!(seen.contains(FIRST) && !seen.contains(SECOND), "{seen}");
    app.state.update(cx, |state, _| state.disconnect());
}

#[gpui_kit::test]
fn the_folders_agents_read_are_picked_in_each_mailbox(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    config.mcp.port = free_port();
    config.mcp.enabled = true;
    config.mcp.all_mailboxes = true;
    config.mcp.deletes = true;
    let host = Rc::new(MoreMailboxes::default());
    let second = host.stage(DemoSource::second(NOW));
    let mailbox = Mailbox {
        agents_home: Some(home.path().into()),
        host: Some(host.clone()),
        ..Mailbox::default()
    };
    let app = App::start_on(cx, config, mailbox);
    let mut agent = app.agent(cx);
    let hub = app.read(cx, |state| state.agent_hub().unwrap());
    *host.agents.borrow_mut() = Some((home.path().into(), hub));
    app.click(cx, "add-mailbox");
    let shown = app.shown(cx);
    let row = cx.update(|cx| shown.read(cx).listed()[0].id);
    app.press(cx, &["g", "m"]);

    // Both have an inbox. The second mailbox comes last, just above what agents may change.
    app.open_settings(cx, "AI agents");
    app.click_above(cx, "Inbox", "Save drafts");
    let folders = app.read(cx, |state| state.config().mcp.folders.clone());
    assert_eq!(folders, ["studio-inbox"]);
    let seen = agent.call("list_folders", serde_json::json!({}));
    assert_eq!(seen.matches("folder_id").count(), 1, "{seen}");
    app.press(cx, &["escape"]);

    // Done with no window, in the mailbox that was not shown: the next window tells it.
    cx.update_window(app.window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    agent.call(
        "delete_messages",
        serde_json::json!({ "message_ids": [1_000_000_000 + row] }),
    );
    for _ in 0..1000 {
        cx.run_until_parked();
        if second.server_message("studio-01").unwrap().0 == "studio-deleted" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        second.server_message("studio-01").unwrap().0,
        "studio-deleted"
    );
    let mailboxes = app.mailboxes.clone();
    let window = cx.open_window(size(px(1280.), px(820.)), move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(mailboxes, window, cx));
        Root::new(workspace, window, cx)
    });
    cx.run_until_parked();
    let told = cx
        .update_window(window.into(), |_, window, cx| {
            use gpui_kit::component::WindowExt as _;
            window.notifications(cx).len()
        })
        .unwrap();
    assert_eq!(told, 1);
    app.state.update(cx, |state, _| state.disconnect());
}

// ---------------------------------------------------------------------------------------
// New mail, outside the window
// ---------------------------------------------------------------------------------------

/// Puts new mail in a folder of the "server".
fn receive(source: &DemoSource, folder: &str, id: &str, subject: &str) {
    let header = NewMessage {
        remote_id: id.into(),
        sender: Recipient::new("Katherine Johnson", "katherine.johnson@example.com"),
        subject: subject.into(),
        preview: "Hello,\n\nthe numbers are in.".into(),
        received_at: Some(NOW + 60_000),
        ..NewMessage::default()
    };
    source.add_message(folder, header, BodyContent::Text("Hello".into()));
}

impl App {
    /// The user works in another program.
    fn leave(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window.into(), cx).deactivate_window();
    }

    fn close_window(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }

    /// Looks for new mail in every mailbox, as the timer does.
    fn check_mail(&self, cx: &mut TestAppContext) {
        self.mailboxes
            .update(cx, |mailboxes, cx| mailboxes.check_mail(cx));
        cx.run_until_parked();
    }

    fn opened(&self, cx: &mut TestAppContext) -> Option<String> {
        let shown = self.mailboxes.read_with(cx, |it, _| it.shown().clone());
        shown.read_with(cx, |state, _| {
            let opened = state.opened.as_ref();
            opened.map(|opened| opened.message.remote_id.clone())
        })
    }
}

/// The titles of the notifications the OS shows now.
fn on_the_desktop(cx: &TestAppContext) -> Vec<String> {
    let delivered = cx.delivered_system_notifications().into_iter();
    delivered.map(|it| it.title.to_string()).collect()
}

fn click_on(cx: &mut TestAppContext, notification: &SystemNotification) {
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: notification.tag.clone(),
        action_id: None,
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn new_mail_makes_a_notification_that_opens_it(cx: &mut TestAppContext) {
    let app = App::start(cx);
    assert!(on_the_desktop(cx).is_empty(), "the first sync is no news");
    app.press(cx, &["g", "s"]);
    app.leave(cx);
    receive(&app.source, "inbox", "new-1", "Orbit");
    app.check_mail(cx);
    let shown = cx.delivered_system_notifications();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title, "Katherine Johnson");
    assert_eq!(shown[0].body, "Orbit\nHello, the numbers are in.");
    app.check_mail(cx);
    assert_eq!(cx.shown_system_notifications().len(), 1, "told once");

    click_on(cx, &shown[0]);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
    assert_eq!(app.selected(cx).as_deref(), Some("new-1"));
    assert_eq!(app.opened(cx).as_deref(), Some("new-1"));
    assert!(on_the_desktop(cx).is_empty());
}

#[gpui_kit::test]
fn mail_that_comes_before_the_eyes_of_the_user_makes_no_notification(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.in_window(cx, |window, _| window.activate_window());
    receive(&app.source, "inbox", "new-1", "Seen");
    app.check_mail(cx);
    assert_eq!(app.listed(cx).len(), 8);
    assert!(cx.shown_system_notifications().is_empty());

    // Another folder is in front: nothing shows it come.
    app.press(cx, &["g", "s"]);
    receive(&app.source, "inbox", "new-2", "Not seen");
    app.check_mail(cx);
    assert_eq!(cx.shown_system_notifications().len(), 1);
}

#[gpui_kit::test]
fn the_settings_and_do_not_disturb_keep_quiet(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let set = |cx: &mut TestAppContext, enabled, do_not_disturb| {
        app.state.update(cx, |state, cx| {
            let notifications = Notifications {
                enabled,
                do_not_disturb,
                ..Notifications::default()
            };
            state.set_notifications(notifications, cx);
        });
    };
    app.leave(cx);
    set(cx, false, false);
    receive(&app.source, "inbox", "new-1", "Off");
    app.check_mail(cx);
    set(cx, true, true);
    receive(&app.source, "inbox", "new-2", "Quiet");
    app.check_mail(cx);
    assert!(cx.shown_system_notifications().is_empty());

    // From the palette. What came in the meantime is not told afterwards.
    app.in_window(cx, |window, cx| {
        app.workspace.update(cx, |workspace, cx| {
            workspace.perform("do_not_disturb", window, cx);
        });
    });
    app.leave(cx);
    receive(&app.source, "inbox", "new-3", "Back");
    app.check_mail(cx);
    let shown = cx.shown_system_notifications();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].body.starts_with("Back"));
}

#[gpui_kit::test]
fn much_mail_at_once_makes_one_notification(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.leave(cx);
    for index in 0..5 {
        receive(&app.source, "inbox", &format!("new-{index}"), "Many");
    }
    app.check_mail(cx);
    assert_eq!(on_the_desktop(cx), ["5 new messages"]);

    // One is read on another device, and as many come again.
    app.source.edit_message("new-0", |it| it.is_read = true);
    for index in 5..10 {
        receive(&app.source, "inbox", &format!("new-{index}"), "Many");
    }
    app.check_mail(cx);
    assert_eq!(on_the_desktop(cx), ["9 new messages"]);

    app.press(cx, &["g", "s"]);
    let shown = cx.delivered_system_notifications();
    click_on(cx, &shown[0]);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
    assert_eq!(app.opened(cx), None);
}

#[gpui_kit::test]
fn a_notification_goes_once_its_message_is_read_or_gone(cx: &mut TestAppContext) {
    let app = App::start(cx);
    app.leave(cx);
    receive(&app.source, "inbox", "new-1", "One");
    receive(&app.source, "inbox", "new-2", "Two");
    app.check_mail(cx);
    assert_eq!(on_the_desktop(cx).len(), 2);
    app.source.edit_message("new-1", |it| it.is_read = true);
    app.check_mail(cx);
    let left = cx.delivered_system_notifications();
    assert_eq!(left.len(), 1);
    assert!(left[0].body.starts_with("Two"));
    app.source.remove_message("new-2");
    app.check_mail(cx);
    assert!(on_the_desktop(cx).is_empty());

    // One that stayed on the desktop all the same leads to the inbox.
    app.press(cx, &["g", "s"]);
    click_on(cx, &left[0]);
    assert_eq!(app.open_folder(cx), FolderKind::Inbox);
    assert_eq!(app.opened(cx), None);
}

#[gpui_kit::test]
fn a_notification_of_another_mailbox_saves_the_message_being_written(cx: &mut TestAppContext) {
    let (app, _, second) = App::start_with_two(cx, None);
    app.press(cx, &["g", "m", "c"]);
    app.type_text(cx, "grace.hopper@example.com");
    app.leave(cx);
    receive(&second, "studio-inbox", "new-1", "Studio");
    app.check_mail(cx);
    let shown = cx.delivered_system_notifications();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].title,
        format!("Katherine Johnson · {SECOND}"),
        "it names the mailbox when there are several"
    );

    click_on(cx, &shown[0]);
    assert!(!app.composing(cx));
    assert_eq!(app.written("drafts").len(), 1);
    assert_eq!(app.shown_address(cx).as_deref(), Some(SECOND));
    assert_eq!(app.opened(cx).as_deref(), Some("new-1"));
}

#[gpui_kit::test]
fn without_a_window_the_next_one_opens_on_the_message(cx: &mut TestAppContext) {
    let (app, _, second) = App::start_with_two(cx, None);
    app.press(cx, &["g", "m"]);
    app.close_window(cx);
    receive(&second, "studio-inbox", "new-1", "Studio");
    app.check_mail(cx);
    let shown = cx.delivered_system_notifications();
    assert_eq!(shown.len(), 1);
    click_on(cx, &shown[0]);
    let address = app.mailboxes.read_with(cx, |mailboxes, cx| {
        let account = mailboxes.shown().read(cx).account.as_ref();
        account.map(|account| account.address.clone())
    });
    assert_eq!(address.as_deref(), Some(SECOND));
    assert_eq!(app.opened(cx).as_deref(), Some("new-1"));
}

#[gpui_kit::test]
fn a_session_that_ends_out_of_sight_is_told_once(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        with_session: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.close_window(cx);
    app.source.set_signed_out(true);
    app.check_mail(cx);
    app.check_mail(cx);
    assert_eq!(on_the_desktop(cx), ["Sign in again"]);
    assert_eq!(cx.shown_system_notifications().len(), 1);

    app.state.update(cx, |state, cx| state.sign_in(cx));
    cx.run_until_parked();
    assert!(on_the_desktop(cx).is_empty());
}

impl App {
    /// Scrolls the settings down until the switch `below` shows, then clicks the nearest one
    /// above it that is called `label`.
    fn click_above(&self, cx: &mut TestAppContext, label: &str, below: &str) {
        for _ in 0..100 {
            let mut clicked = false;
            self.in_window(cx, |window, cx| {
                let limit = window.find_all_by_label(below);
                let limit = limit.iter().find(|it| it.visible());
                if let Some(limit) = limit.map(|it| it.bounds().top()) {
                    let rows = window.find_all_by_label(label);
                    let row = rows
                        .iter()
                        .filter(|row| row.visible() && row.bounds().top() < limit)
                        .max_by_key(|row| row.bounds().top());
                    let at = row.expect("it is in view").bounds().center();
                    window.pointer_move(at, None, cx);
                    window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
                    window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
                    clicked = true;
                    return;
                }
                let event = gpui_kit::ScrollEvent {
                    position: gpui_kit::point(px(800.), px(500.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                    ..Default::default()
                };
                window.dispatch_event(gpui_kit::PlatformInput::Scroll(event), cx);
            });
            if clicked {
                return;
            }
        }
        panic!("{below} is not in the settings");
    }
}

// ---------------------------------------------------------------------------------------
// Meetings
// ---------------------------------------------------------------------------------------

impl App {
    /// The demo mailbox with its messages about meetings, with one of them open.
    fn on_meeting(cx: &mut TestAppContext, remote_id: &str, writes: Writes) -> App {
        let mailbox = Mailbox {
            meetings: true,
            writes: Some(writes),
            ..Mailbox::default()
        };
        let app = App::start_on(cx, Config::default(), mailbox);
        app.open(cx, remote_id);
        app
    }

    fn open(&self, cx: &mut TestAppContext, remote_id: &str) {
        self.state.update(cx, |state, cx| {
            let id = state
                .listed()
                .into_iter()
                .find(|message| message.remote_id == remote_id)
                .map(|message| message.id);
            assert!(id.is_some(), "{remote_id} is not in the list");
            state.select(id, cx);
        });
        cx.run_until_parked();
    }

    fn answering(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.workspace.read(cx).is_answering())
    }

    fn standing(&self, cx: &mut TestAppContext) -> Option<Standing> {
        self.read(cx, |state| match &state.opened.as_ref()?.meeting {
            Some(MeetingView::Ready(meeting)) => Some(meeting.standing),
            _ => None,
        })
    }

    fn shows(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
        let mut shown = false;
        self.in_window(cx, |window, _| shown = window.try_find(id).is_some());
        shown
    }
}

#[gpui_kit::test]
fn an_invitation_is_answered_from_the_keyboard_after_a_confirmation(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
    assert_eq!(app.standing(cx), Some(Standing::Unanswered));
    assert!(app.shows(cx, "meeting-accept") && app.shows(cx, "join-meeting"));
    assert!(!app.shows(cx, "meeting-answer"));

    app.press(cx, &["y"]);
    assert!(app.answering(cx) && app.shows(cx, "meeting-answer"));
    app.type_text(cx, "See you there");
    assert!(app.source.answers().is_empty(), "nothing left yet");

    app.press(cx, &["secondary-enter"]);
    assert_eq!(
        app.source.answers(),
        [(
            "demo-invitation".to_owned(),
            MeetingReply {
                comment: "See you there".into(),
                ..MeetingReply::new(MeetingAnswer::Accept)
            }
        )]
    );
    assert!(!app.answering(cx));

    // Sent once: the same keys again only find nothing being prepared.
    app.press(cx, &["secondary-enter"]);
    assert_eq!(app.source.answers().len(), 1);
}

#[gpui_kit::test]
fn an_answered_invitation_that_is_filed_away_gives_its_place_to_the_next(cx: &mut TestAppContext) {
    for filed in [true, false] {
        let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
        app.source
            .set_settings([(Key::DeleteAnsweredInvitations, Value::Toggle(filed))]);
        let listed = app.listed(cx);
        let position = listed
            .iter()
            .position(|id| id == "demo-invitation")
            .unwrap();
        app.press(cx, &["n", "secondary-enter"]);
        let (folder, _) = app.source.server_message("demo-invitation").unwrap();
        if filed {
            assert_eq!(folder, "deleted");
            assert_eq!(app.selected(cx).as_ref(), listed.get(position + 1));
        } else {
            assert_eq!(folder, "inbox");
            assert_eq!(app.selected(cx).as_deref(), Some("demo-invitation"));
            assert_eq!(app.standing(cx), Some(Standing::Declined));
        }
    }
}

#[gpui_kit::test]
fn an_answer_given_up_never_leaves(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
    app.press(cx, &["t"]);
    assert!(app.answering(cx));
    app.press(cx, &["escape"]);
    assert!(!app.answering(cx));

    // Nor does it follow the user to another message.
    app.press(cx, &["n"]);
    assert!(app.answering(cx));
    app.open(cx, "demo-02");
    assert!(!app.answering(cx));
    app.press(cx, &["secondary-enter"]);
    app.press(cx, &["y"]);
    assert!(!app.answering(cx), "there is nothing to answer here");
    assert!(app.source.answers().is_empty());
}

#[gpui_kit::test]
fn an_answer_can_change_the_calendar_without_an_email(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
    let sent = app.source.server_folder("sent").len();
    app.click(cx, "meeting-accept");
    app.type_text(cx, "Nobody will read this");
    app.click(cx, "meeting-notify");
    app.click(cx, "meeting-send");
    assert_eq!(
        app.source.answers(),
        [(
            "demo-invitation".to_owned(),
            MeetingReply {
                notify: false,
                ..MeetingReply::new(MeetingAnswer::Accept)
            }
        )]
    );
    assert_eq!(app.source.server_folder("sent").len(), sent);
}

#[gpui_kit::test]
fn a_meeting_is_followed_where_outlook_allows_it(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-series", Writes::ALL);
    assert!(app.shows(cx, "meeting-accept") && !app.shows(cx, "meeting-follow"));

    app.open(cx, "demo-invitation");
    app.click(cx, "meeting-propose");
    app.click(cx, "meeting-follow");
    app.click(cx, "meeting-send");
    assert_eq!(
        app.source.answers(),
        [(
            "demo-invitation".to_owned(),
            MeetingReply::new(MeetingAnswer::Follow)
        )],
        "no other time goes with it"
    );
}

#[gpui_kit::test]
fn another_time_is_proposed_only_once_it_is_one(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
    app.click(cx, "meeting-propose");
    // The time the meeting has already is no proposal.
    app.press(cx, &["secondary-enter"]);
    assert!(app.answering(cx) && app.source.answers().is_empty());

    app.press(cx, &["secondary-a"]);
    app.type_text(cx, "2027-01-20 14:00");
    app.press(cx, &["secondary-enter"]);
    assert!(
        app.answering(cx) && app.source.answers().is_empty(),
        "it would end before it starts"
    );

    app.press(cx, &["tab", "secondary-a"]);
    app.type_text(cx, "2027-01-20 15:30");
    app.press(cx, &["secondary-enter"]);
    let answers = app.source.answers();
    let reply = &answers.first().expect("the answer left").1;
    assert_eq!(reply.answer, MeetingAnswer::Tentative);
    let (start, end) = reply.proposed.expect("with another time");
    assert_eq!(end - start, 90 * 60_000);
}

#[gpui_kit::test]
fn an_answer_the_server_does_not_confirm_stays_on_screen(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-invitation", Writes::ALL);
    app.press(cx, &["y"]);
    app.type_text(cx, "See you there");
    app.source.set_offline(true);
    app.press(cx, &["secondary-enter"]);
    assert!(app.answering(cx), "what was typed is kept");
    assert_eq!(app.standing(cx), Some(Standing::Unanswered));
    app.source.set_offline(false);
    assert!(app.source.answers().is_empty(), "it is not sent by itself");
}

#[gpui_kit::test]
fn a_meeting_shows_but_is_not_answered_where_that_is_not_allowed(cx: &mut TestAppContext) {
    let writes = Writes {
        meetings: false,
        ..Writes::ALL
    };
    let app = App::on_meeting(cx, "demo-invitation", writes);
    assert!(app.shows(cx, "meeting") && app.shows(cx, "meeting-in-outlook"));
    assert!(!app.shows(cx, "meeting-accept"));
    app.press(cx, &["y"]);
    assert!(!app.answering(cx));
    app.open(cx, "demo-cancelled");
    assert!(!app.shows(cx, "meeting-remove"));
}

#[gpui_kit::test]
fn a_cancelled_meeting_is_taken_out_of_the_calendar(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-cancelled", Writes::ALL);
    assert!(!app.shows(cx, "meeting-accept"));
    app.click(cx, "meeting-remove");
    assert!(
        app.source
            .calls()
            .contains(&"remove_meeting demo-cancelled".to_owned())
    );
}

#[gpui_kit::test]
fn only_a_message_about_a_meeting_has_its_card(cx: &mut TestAppContext) {
    let app = App::on_meeting(cx, "demo-answer", Writes::ALL);
    assert!(app.shows(cx, "meeting"));
    assert!(!app.shows(cx, "meeting-accept"), "it is an answer already");
    app.open(cx, "demo-02");
    assert!(!app.shows(cx, "meeting"));
}

// ---------------------------------------------------------------------------------------
// Calendar
// ---------------------------------------------------------------------------------------

const REVIEW: &str = "Release plan review, Fri, Jan 15, 2027, 2:00 PM – 3:00 PM";
const CALL: &str = "Call about the invoice, Fri, Jan 15, 2027, 2:00 PM – 2:30 PM";

impl App {
    /// The app on its calendar, with the events of the demo.
    fn start_on_calendar(cx: &mut TestAppContext) -> App {
        App::start_calendar_with(cx, Mailbox::default())
    }

    fn start_calendar_with(cx: &mut TestAppContext, mailbox: Mailbox) -> App {
        let mailbox = Mailbox {
            events: true,
            ..mailbox
        };
        let app = App::start_on(cx, Config::default(), mailbox);
        app.press(cx, &["g", "c"]);
        app
    }

    fn on_calendar(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.workspace.read(cx).calendar_shown())
    }

    /// Whether something with this label is in the window.
    fn says(&self, cx: &mut TestAppContext, label: &str) -> bool {
        let mut found = false;
        self.in_window(cx, |window, _| {
            found = !window.find_all_by_label(label).is_empty()
        });
        found
    }

    /// Where the thing with this label is drawn.
    fn bounds_of_label(
        &self,
        cx: &mut TestAppContext,
        label: &str,
    ) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        let mut bounds = None;
        self.in_window(cx, |window, _| {
            bounds = window
                .find_all_by_label(label)
                .first()
                .map(|it| it.bounds());
        });
        bounds.unwrap_or_else(|| panic!("nothing is called {label}"))
    }

    fn days(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let days = self.workspace.read(cx).calendar_days(cx);
            days.iter().map(ToString::to_string).collect()
        })
    }
}

#[gpui_kit::test]
fn the_calendar_opens_on_the_work_week_and_gives_the_mail_back_as_it_was(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        events: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["j", "j"]);
    let selected = app.selected(cx);
    app.click(cx, "tab-calendar");
    assert!(app.on_calendar(cx));
    assert_eq!(app.days(cx).len(), 5);
    assert!(app.says(cx, "Jan 11 – 15, 2027"));
    assert!(app.says(cx, REVIEW));
    assert!(app.says(cx, "Team offsite, Wed, Jan 13, 2027 – Thu, Jan 14, 2027"));
    assert!(!app.is_shown(cx, "cmd-delete"), "the mail is not in sight");
    app.click(cx, "tab-mail");
    assert!(!app.on_calendar(cx));
    assert_eq!(app.selected(cx), selected);
    app.press(cx, &["j"]);
    assert_ne!(app.selected(cx), selected, "the keys are back on the list");
}

#[gpui_kit::test]
fn an_event_of_whole_days_goes_across_them(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    let wednesday = app.bounds_of_label(cx, "Stand-up, Wed, Jan 13, 2027, 9:30 AM – 9:45 AM");
    let thursday = app.bounds_of_label(cx, "Stand-up, Thu, Jan 14, 2027, 9:30 AM – 9:45 AM");
    let offsite = app.bounds_of_label(cx, "Team offsite, Wed, Jan 13, 2027 – Thu, Jan 14, 2027");
    let near = |a: gpui_kit::Pixels, b: gpui_kit::Pixels| (a - b).abs() < px(8.);
    assert!(near(offsite.left(), wednesday.left()), "{offsite:?}");
    assert!(near(offsite.right(), thursday.right()), "{offsite:?}");
}

#[gpui_kit::test]
fn the_keys_of_the_mail_do_nothing_to_it_from_the_calendar(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        events: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["j"]);
    app.press(cx, &["g", "c"]);
    let before = (app.selected(cx), app.listed(cx));
    app.source.clear_calls();
    app.press(
        cx,
        &[
            "e",
            "#",
            "delete",
            "u",
            "s",
            "v",
            "r",
            "a",
            "f",
            "i",
            "shift-i",
            "y",
            "n",
            "p",
            "shift-g",
            "]",
            "secondary-enter",
        ],
    );
    assert!(app.on_calendar(cx) && !app.composing(cx) && !app.has_dialog(cx));
    assert_eq!((app.selected(cx), app.listed(cx)), before);
    assert_eq!(app.source.calls(), Vec::<String>::new());
    assert!(!app.read(cx, |state| state.by_conversation));
}

#[gpui_kit::test]
fn the_view_and_the_days_follow_the_keys(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.press(cx, &["right"]);
    assert_eq!(app.days(cx)[0], "2027-01-18");
    app.press(cx, &["w"]);
    assert_eq!(app.days(cx).len(), 7);
    app.press(cx, &["t", "d"]);
    assert_eq!(app.days(cx), ["2027-01-15"]);
    app.press(cx, &["left"]);
    assert_eq!(app.days(cx), ["2027-01-14"]);
    app.press(cx, &["x"]);
    assert_eq!(app.days(cx)[0], "2027-01-11");
    let view = app.read(cx, |state| state.config().calendar.view);
    assert_eq!(view, CalendarView::WorkWeek);
    app.click(cx, "calendar_next");
    app.click(cx, "calendar_today");
    assert_eq!(app.days(cx)[0], "2027-01-11");
}

#[gpui_kit::test]
fn the_keys_of_the_calendar_stay_out_of_what_is_typed(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    let days = app.days(cx);
    app.press(cx, &["secondary-k"]);
    assert!(app.has_dialog(cx));
    app.press(cx, &["w", "d", "t", "x", "left", "right"]);
    assert!(app.has_dialog(cx));
    assert_eq!(app.days(cx), days);
}

#[gpui_kit::test]
fn the_keys_of_the_calendar_still_work_after_a_click(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.click(cx, "calendar_next");
    app.press(cx, &["w"]);
    assert_eq!(app.days(cx).len(), 7, "after a button of the bar");
    app.press(cx, &["t"]);
    app.click_label(cx, REVIEW);
    app.press(cx, &["d"]);
    assert_eq!(app.days(cx).len(), 1, "after an event");
    app.click(cx, "tab-calendar");
    app.press(cx, &["x"]);
    assert_eq!(app.days(cx).len(), 5, "after the tab");
}

#[gpui_kit::test]
fn an_event_opens_with_what_it_is_about_and_closes(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.press(cx, &["j"]);
    assert!(app.is_shown(cx, "event-details"));
    assert!(
        app.says(cx, "Release plan review"),
        "what comes next is first"
    );
    assert!(app.is_shown(cx, "join-event"));
    assert!(
        app.source
            .calls()
            .contains(&"event event-review".to_owned())
    );
    app.press(cx, &["secondary-r"]);
    assert!(app.says(cx, "Release plan review"), "it stays open");
    app.press(cx, &["j"]);
    assert!(app.says(cx, "Reading group"));
    app.press(cx, &["escape"]);
    assert!(!app.is_shown(cx, "event-details") && app.on_calendar(cx));
    app.click_label(cx, REVIEW);
    assert!(app.says(cx, "Release plan review"));
}

#[gpui_kit::test]
fn what_comes_next_is_in_the_status_bar_and_leads_to_the_calendar(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        events: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    let next = app.read(cx, |state| state.next_event().map(|it| it.subject.clone()));
    assert_eq!(next.as_deref(), Some("Release plan review"));
    app.click(cx, "status-next-event");
    assert!(app.on_calendar(cx) && app.is_shown(cx, "event-details"));
    drop(app);
    let app = App::start(cx);
    assert!(!app.is_shown(cx, "status-next-event"), "nothing to come");
}

#[gpui_kit::test]
fn a_calendar_that_cannot_be_read_does_not_disturb_the_mail(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.source.break_calendar(true);
    app.press(cx, &["secondary-r"]);
    let days = app.days(cx);
    let (first, last) = (days[0].parse().unwrap(), days[4].parse().unwrap());
    let status = app.read(cx, |state| state.calendar_status(first, last));
    assert!(status.failure.is_some() && status.known);
    assert_eq!(app.read(cx, |state| state.activity.clone()), Activity::Idle);
    assert!(app.says(cx, REVIEW), "what was read before is still there");
    app.source.break_calendar(false);
    app.source.remove_event("event-review");
    app.press(cx, &["secondary-r"]);
    let status = app.read(cx, |state| state.calendar_status(first, last));
    assert_eq!(status.failure, None);
    assert!(!app.says(cx, REVIEW), "it was taken out elsewhere");
}

#[gpui_kit::test]
fn a_calendar_that_keeps_failing_is_not_asked_after_every_sync(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.source.break_calendar(true);
    app.press(cx, &["secondary-r"]);
    app.source.clear_calls();
    for _ in 0..3 {
        cx.update(|cx| app.state.update(cx, |state, cx| state.sync(cx)));
        cx.run_until_parked();
    }
    let calls = app.source.calls();
    assert!(calls.iter().any(|call| call.starts_with("messages")));
    assert!(!calls.iter().any(|call| call.starts_with("events")));
    app.press(cx, &["secondary-r"]);
    let calls = app.source.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("events")),
        "the user asked"
    );
}

#[gpui_kit::test]
fn a_message_being_written_waits_behind_the_calendar(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        events: true,
        ..Mailbox::default()
    };
    let app = App::start_on(cx, Config::default(), mailbox);
    app.press(cx, &["c"]);
    assert!(app.composing(cx));
    app.click(cx, "tab-calendar");
    app.press(cx, &["escape", "secondary-enter"]);
    assert!(app.on_calendar(cx) && app.composing(cx));
    app.press(cx, &["g", "i"]);
    assert!(!app.on_calendar(cx) && app.composing(cx));
}

#[gpui_kit::test]
fn a_search_from_the_calendar_shows_what_it_finds(cx: &mut TestAppContext) {
    let app = App::start_on_calendar(cx);
    app.press(cx, &["/"]);
    assert!(!app.on_calendar(cx));
    app.type_text(cx, "design");
    assert!(app.read(cx, |state| state.search.is_some()));
}

#[gpui_kit::test]
fn the_calendars_of_two_mailboxes_are_shown_together_or_one_by_one(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let host = Rc::new(MoreMailboxes::default());
    let second = DemoSource::second(NOW);
    second.add_second_events(NOW, &TimeZone::UTC);
    let second = host.stage(second);
    let mailbox = Mailbox {
        host: Some(host.clone()),
        config_path: Some(path.clone()),
        ..Mailbox::default()
    };
    let app = App::start_calendar_with(cx, mailbox);
    app.press(cx, &["g", "i"]);
    app.click(cx, "add-mailbox");
    assert_eq!(app.shown_address(cx).as_deref(), Some(SECOND));
    app.press(cx, &["g", "c"]);
    assert!(app.says(cx, REVIEW) && app.says(cx, CALL));

    // Each is asked for its own events only.
    app.source.clear_calls();
    second.clear_calls();
    app.click_label(cx, CALL);
    assert!(second.calls().contains(&"event studio-call".to_owned()));
    assert_eq!(app.source.calls(), Vec::<String>::new());
    assert!(app.says(cx, "Call about the invoice"));

    app.click_label(cx, "Demo User (Studio) demo.user@example.org");
    assert!(app.says(cx, REVIEW) && !app.says(cx, CALL));
    assert!(
        !app.is_shown(cx, "event-details"),
        "it went with its calendar"
    );
    assert_eq!(Config::load(&path).unwrap().calendar.hidden_mailboxes, [2]);
    app.click_label(cx, "Demo User (Studio) demo.user@example.org");
    assert!(app.says(cx, CALL));
    app.press(cx, &["w"]);
    assert_eq!(app.days(cx).len(), 7, "the keys work after a click there");
    app.press(cx, &["x"]);

    // One that has to sign in again keeps what it had, and the other goes on.
    second.set_signed_out(true);
    app.source.remove_event("event-review");
    app.press(cx, &["secondary-r"]);
    assert!(app.says(cx, CALL) && !app.says(cx, REVIEW));
    assert!(app.is_shown(cx, "status-next-event"));

    // A mailbox that is removed takes its events along.
    app.click_label(cx, "Demo User (Studio) demo.user@example.org");
    app.press(cx, &["g", "i"]);
    app.click(cx, "remove-mailbox");
    app.press(cx, &["enter"]);
    app.press(cx, &["g", "c"]);
    assert!(!app.says(cx, CALL));
    let hidden = Config::load(&path).unwrap().calendar.hidden_mailboxes;
    assert!(hidden.is_empty(), "its number may be given to another");
}

#[gpui_kit::test]
fn the_calendar_speaks_french(cx: &mut TestAppContext) {
    let mailbox = Mailbox {
        french: true,
        ..Mailbox::default()
    };
    let app = App::start_calendar_with(cx, mailbox);
    assert!(app.says(cx, "11 – 15 janv. 2027"));
    assert!(app.says(cx, "Release plan review, ven. 15 janv. 2027, 14:00 – 15:00"));
}

//! Rustlook: a native client for Outlook (Microsoft 365), built with GPUI.
//!
//! The binary is a thin shell around [`run`]. The modules are public so that the UI tests can
//! mount the real window.

use std::sync::Arc;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    App, AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use rustlook_core::bridge::engine::{self as web_engine, EngineConfig};
use rustlook_core::bridge::{LiveBridge, LiveOptions};
use rustlook_core::config::{self, Config};
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::owa_source::{self, OwaSource};
use rustlook_core::paths::AppPaths;
use rustlook_core::source::Session;
use rustlook_core::store::Store;
use rustlook_core::update::{Build, Package};
use rustlook_core::{APP_NAME, logging};

pub mod compose;
pub mod dates;
pub mod i18n;
pub mod keymap;
pub mod logo;
pub mod mail_view;
pub mod palette;
pub mod pictures;
pub mod settings;
pub mod state;
pub mod theme;
pub mod updates;
pub mod workspace;

use state::{AppState, EngineRuntime};
use updates::{GitHub, Updates};
use workspace::Workspace;

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Arguments {
    /// Run on an invented mailbox that lives in memory.
    demo: bool,
    /// Extra messages in the demo inbox, to try long lists.
    demo_messages: usize,
}

impl Arguments {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Arguments, String> {
        let mut parsed = Arguments::default();
        let mut arguments = arguments.peekable();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--demo" => parsed.demo = true,
                "--demo-messages" => {
                    parsed.demo = true;
                    parsed.demo_messages = arguments
                        .next()
                        .and_then(|count| count.parse().ok())
                        .ok_or("--demo-messages needs a number")?;
                }
                other => return Err(format!("unknown argument `{other}`")),
            }
        }
        Ok(parsed)
    }
}

fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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

/// The mailbox the app runs on.
struct Backend {
    engine: MailEngine,
    /// The connection to open and to sign in to. The demo mailbox has none.
    session: Option<Arc<dyn Session>>,
    demo: bool,
}

/// An invented mailbox in memory.
fn demo_backend(config: &Config, filler: usize) -> Backend {
    let now = jiff::Timestamp::now().as_millisecond();
    let source = Arc::new(DemoSource::sample(now, filler));
    let store = Arc::new(Store::open_in_memory().expect("an in-memory cache opens"));
    Backend {
        engine: MailEngine::new(store, source, SyncOptions::from(&config.sync)),
        session: None,
        demo: true,
    }
}

/// The user's mailbox, through Outlook Web in Rustlook's own browser profile, with the cache
/// on disk.
///
/// The mailbox is only read unless the settings allow some changes, and then only those
/// whose requests have been proven on a real mailbox: the engine refuses every other action
/// before it reaches the cache or the server.
fn live_backend(config: &Config) -> Result<Backend, String> {
    let paths = AppPaths::detect().ok_or("the OS gives no home folder")?;
    let database = paths.database();
    if let Some(folder) = database.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
    }
    let store = Store::open(&database)
        .map_err(|error| format!("cannot open the cache {}: {error}", database.display()))?;
    // The session of an earlier run is expected: the browser window stays hidden until the
    // user asks to sign in.
    let options = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = {
        let _runtime = state::runtime().enter();
        let mut engine = EngineConfig::new(paths.browser_profile());
        engine.kind = match config.engine.kind {
            config::EngineKind::Auto => web_engine::EngineKind::Auto,
            config::EngineKind::Chromium => web_engine::EngineKind::Chromium,
        };
        engine.browser_path = config.engine.browser_path.clone();
        Arc::new(LiveBridge::new(web_engine::create(engine), options))
    };
    // What the settings ask for, within what has been proven on a real mailbox.
    let writes = owa_source::proven(config.mailbox.permissions());
    let source = Arc::new(
        OwaSource::new(bridge.clone())
            .allowing(writes)
            .threading_replies(owa_source::THREADED_REPLIES_PROVEN),
    );
    Ok(Backend {
        engine: MailEngine::new(Arc::new(store), source, SyncOptions::from(&config.sync))
            .with_attachment_dir(paths.attachments_dir())
            .allowing(writes),
        session: Some(bridge),
        demo: false,
    })
}

/// Starts the app and returns when it quits.
pub fn run() {
    logging::init("info");
    let arguments = match Arguments::parse(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(problem) => {
            eprintln!("{problem}\nusage: rustlook [--demo] [--demo-messages <count>]");
            std::process::exit(2);
        }
    };
    let config_path = AppPaths::detect().map(|paths| paths.config_file());
    let (config, config_problem) = match &config_path {
        Some(path) => Config::load_or_default(path),
        None => (Config::default(), None),
    };
    if let Some(problem) = config_problem {
        tracing::warn!(%problem, "using the default settings");
    }
    i18n::set_language(i18n::resolve(
        config.general.language,
        sys_locale::get_locale().as_deref(),
    ));

    let backend = if arguments.demo {
        demo_backend(&config, arguments.demo_messages)
    } else {
        match live_backend(&config) {
            Ok(backend) => backend,
            Err(problem) => {
                eprintln!("{problem}");
                std::process::exit(1);
            }
        }
    };

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        // For the remote pictures of a message, once the user has asked for them.
        .with_http_client(Arc::new(pictures::PictureClient::new()))
        .run(move |cx| {
            gpui_kit::init(cx);
            logo::show_in_dock();
            theme::apply(config.general.theme, config.general.font_size, cx);
            for problem in keymap::init(cx, &config.keys) {
                tracing::warn!(%problem, "key binding ignored");
            }
            let options = window_options(cx);
            // The demo mailbox makes no request, and a build of one's own has no newer one.
            let updates = Build::current().filter(|_| !backend.demo).map(|build| {
                cx.new(|cx| {
                    let mut updates = Updates::new(
                        build,
                        Package::detect(),
                        Arc::new(GitHub::new()),
                        EngineRuntime::Tokio,
                        &config.updates,
                    );
                    updates.start(cx);
                    updates
                })
            });
            let state = cx.new(|cx| {
                let mut state = AppState::new(backend.engine, config, backend.demo);
                if let Some(session) = backend.session {
                    state = state.with_session(session);
                    state.start_polling(cx);
                    // The settings of the demo mailbox are not worth keeping.
                    if let Some(path) = config_path {
                        state = state.with_config_path(path);
                    }
                }
                if let Some(updates) = updates {
                    state = state.with_updates(updates);
                }
                state.load_cache(cx);
                state.sync(cx);
                state
            });
            // The engine behind the session is closed before the app is gone, so that it
            // writes the session to disk.
            let closing = state.clone();
            cx.on_app_quit(move |cx| {
                closing.update(cx, |state, _| state.disconnect());
                async {}
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Workspace::new(state, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Arguments, String> {
        Arguments::parse(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn the_command_line_is_small() {
        assert_eq!(parse(&[]).unwrap(), Arguments::default());
        assert!(parse(&["--demo"]).unwrap().demo);
        let long = parse(&["--demo-messages", "5000"]).unwrap();
        assert!(long.demo);
        assert_eq!(long.demo_messages, 5000);
        assert!(parse(&["--demo-messages"]).is_err());
        assert!(parse(&["--demo-messages", "many"]).is_err());
        assert!(parse(&["--what"]).is_err());
    }
}

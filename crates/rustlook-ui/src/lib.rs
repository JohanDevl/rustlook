//! Rustlook: a native client for Outlook (Microsoft 365), built with GPUI.
//!
//! The binary is a thin shell around [`run`]. The modules are public so that the UI tests can
//! mount the real window.

use std::sync::Arc;

use gpui_kit::{AppContext as _, QuitMode};
use rustlook_core::bridge::engine::{self as web_engine, EngineConfig};
use rustlook_core::bridge::{LiveBridge, LiveOptions};
use rustlook_core::config::{self, Config};
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::logging;
use rustlook_core::owa_source::{self, OwaSource};
use rustlook_core::paths::AppPaths;
use rustlook_core::source::Session;
use rustlook_core::store::Store;
use rustlook_core::update::{Build, Package};
use rustlook_mcp::Machine;

pub mod agent;
pub mod compose;
pub mod dates;
pub mod i18n;
pub mod instance;
pub mod keymap;
pub mod logo;
pub mod mail_view;
pub mod palette;
pub mod person;
pub mod pictures;
pub mod settings;
pub mod shell;
pub mod state;
pub mod theme;
pub mod tray;
pub mod updates;
pub mod workspace;

use instance::Claim;
use shell::Request;
use state::{AppState, EngineRuntime};
use tray::Tray;
use updates::{GitHub, Updates};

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

    // What the tray icon and later starts ask for, until the app quits.
    let (requests, mut asked) = tokio::sync::mpsc::unbounded_channel::<Request>();
    // Before the cache and the browser are touched: they belong to the one that runs. The
    // demo shares nothing with it.
    let instance = match AppPaths::detect().filter(|_| !arguments.demo) {
        Some(paths) => {
            match instance::claim(paths.data_dir(), state::runtime(), requests.clone()) {
                Claim::First(instance) => Some(instance),
                Claim::HandedOver => {
                    tracing::info!("Rustlook already runs: it shows its window");
                    return;
                }
            }
        }
        None => None,
    };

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

    let application = gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        // For the remote pictures of a message, once the user has asked for them.
        .with_http_client(Arc::new(pictures::PictureClient::new()))
        // `shell` decides what closing the window does.
        .with_quit_mode(QuitMode::Explicit);
    // A click on the Dock icon, on macOS.
    application.on_reopen(shell::show);
    application.run(move |cx| {
        gpui_kit::init(cx);
        logo::show_in_dock();
        theme::apply(config.general.theme, config.general.font_size, cx);
        for problem in keymap::init(cx, &config.keys) {
            tracing::warn!(%problem, "key binding ignored");
        }
        keymap::quit_without_a_window(cx);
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
                if let (Some(machine), Some(paths)) = (Machine::detect(), AppPaths::detect()) {
                    state = state.with_agents(machine, paths.agents_dir(), cx);
                }
            }
            if let Some(updates) = updates {
                state = state.with_updates(updates);
            }
            state.load_cache(cx);
            state.sync(cx);
            state
        });
        let tray = Tray::new(requests)
            .inspect_err(|error| tracing::warn!(%error, "no tray icon: closing the window quits"))
            .ok();
        shell::init(state, tray, instance, cx);
        cx.on_app_quit(|cx| {
            shell::shut_down(cx);
            async {}
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(request) = asked.recv().await {
                cx.update(|cx| shell::handle(request, cx));
            }
        })
        .detach();
        shell::show(cx);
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

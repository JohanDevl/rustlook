//! Rustlook: a native client for Outlook (Microsoft 365), built with GPUI.
//!
//! The binary is a thin shell around [`run`]. The modules are public so that the UI tests can
//! mount the real window.

use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use rustlook_core::config::{self, Config};
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::paths::AppPaths;
use rustlook_core::store::Store;
use rustlook_core::{APP_NAME, logging};

pub mod dates;
pub mod i18n;
pub mod keymap;
pub mod palette;
pub mod state;
pub mod workspace;

use state::AppState;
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
    let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(760.0), px(480.0))),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    }
}

fn apply_theme(theme: config::Theme, font_size: f32, cx: &mut App) {
    Theme::global_mut(cx).font_size = px(font_size);
    match theme {
        config::Theme::System => Theme::sync_system_appearance(None, cx),
        config::Theme::Dark => Theme::change(ThemeMode::Dark, None, cx),
        config::Theme::Light => Theme::change(ThemeMode::Light, None, cx),
    }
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
    let (config, config_problem) = match AppPaths::detect() {
        Some(paths) => Config::load_or_default(&paths.config_file()),
        None => (Config::default(), None),
    };
    if let Some(problem) = config_problem {
        tracing::warn!(%problem, "using the default settings");
    }
    i18n::set_language(i18n::resolve(
        config.general.language,
        sys_locale::get_locale().as_deref(),
    ));

    // Until the Outlook Web source is wired in, the app runs on the demo mailbox.
    if !arguments.demo {
        tracing::info!("no live mailbox yet: starting on the demo mailbox");
    }
    let now = jiff::Timestamp::now().as_millisecond();
    let source = Arc::new(DemoSource::sample(now, arguments.demo_messages));
    let store = Arc::new(Store::open_in_memory().expect("an in-memory cache opens"));
    let engine = MailEngine::new(store, source, SyncOptions::from(&config.sync));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_theme(config.general.theme, config.general.font_size, cx);
            for problem in keymap::init(cx, &config.keys) {
                tracing::warn!(%problem, "key binding ignored");
            }
            let options = window_options(cx);
            let state = cx.new(|cx| {
                let mut state = AppState::new(engine, config, true);
                state.load_cache(cx);
                state.sync(cx);
                state
            });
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

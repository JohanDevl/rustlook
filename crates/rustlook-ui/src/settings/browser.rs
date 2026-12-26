//! The browser Rustlook reaches Outlook with: one choice among those installed here.

use std::path::{Path, PathBuf};

use gpui_kit::component::setting::{SettingField, SettingItem};
use gpui_kit::{App, Axis, Entity, PathPromptOptions, SharedString};
use rustlook_core::bridge::engine::locate::{self, InstalledBrowser};
use rustlook_core::config::{Engine, EngineKind};

use crate::i18n::{Text, t};
use crate::state::AppState;

const AUTOMATIC: &str = "automatic";
const OTHER: &str = "other";

/// What the settings know of the browsers while they are open.
pub struct Browsers {
    installed: Vec<InstalledBrowser>,
    /// Whether the last file picked could not be used.
    refused: bool,
}

impl Browsers {
    /// Looks for the browsers of this computer.
    pub fn find() -> Self {
        Browsers {
            installed: locate::installed_browsers(),
            refused: false,
        }
    }
}

/// The program the settings ask for. `None` leaves the choice to Rustlook.
fn chosen(engine: &Engine, installed: &[InstalledBrowser], windows: bool) -> Option<PathBuf> {
    match engine.kind {
        // WebView2 does not use the path.
        EngineKind::Auto if windows => None,
        // There, a Chromium browser is not what Rustlook takes by itself.
        EngineKind::Chromium if windows => engine
            .browser_path
            .clone()
            .or_else(|| installed.first().map(|browser| browser.path.clone())),
        _ => engine.browser_path.clone(),
    }
}

/// The choices, by the value the menu gives back.
fn options(
    chosen: Option<&Path>,
    installed: &[InstalledBrowser],
    windows: bool,
) -> Vec<(SharedString, SharedString)> {
    let automatic = if windows {
        t(Text::BrowserBuiltIn)
    } else {
        installed
            .first()
            .map_or(t(Text::BrowserNone), |browser| browser.name)
    };
    let mut options = vec![(
        AUTOMATIC.into(),
        format!("{} ({automatic})", t(Text::BrowserAuto)).into(),
    )];
    options.extend(
        installed
            .iter()
            .map(|browser| (value(&browser.path), browser.name.into())),
    );
    if let Some(path) = chosen.filter(|path| !is_listed(path, installed)) {
        let name = path.file_stem().unwrap_or(path.as_os_str());
        options.push((value(path), name.to_string_lossy().into_owned().into()));
    }
    options.push((OTHER.into(), t(Text::BrowserOther).into()));
    options
}

fn is_listed(path: &Path, installed: &[InstalledBrowser]) -> bool {
    installed.iter().any(|browser| browser.path == path)
}

fn value(path: &Path) -> SharedString {
    path.display().to_string().into()
}

pub fn setting(state: &Entity<AppState>, browsers: &Entity<Browsers>, cx: &App) -> SettingItem {
    let windows = cfg!(windows);
    let known = browsers.read(cx);
    let chosen = chosen(&state.read(cx).config().engine, &known.installed, windows);

    let mut help = Vec::new();
    if known.refused {
        help.push(t(Text::BrowserNotAProgram).to_owned());
    }
    match &chosen {
        Some(path) if !path.is_file() => {
            help.push(format!("{} ({})", t(Text::BrowserMissing), path.display()));
        }
        Some(path) if !is_listed(path, &known.installed) => {
            help.push(format!("{}.", path.display()));
        }
        None if windows => help.push(t(Text::BrowserStaysSignedIn).to_owned()),
        None if known.installed.is_empty() => {
            help.push(t(Text::BrowserInstallOne).to_owned());
        }
        _ => {}
    }
    help.push(t(Text::BrowserRestart).to_owned());

    let options = options(chosen.as_deref(), &known.installed, windows);
    let current = chosen.as_deref().map_or(AUTOMATIC.into(), value);
    let (state, browsers) = (state.clone(), browsers.clone());
    SettingItem::new(
        t(Text::BrowserKind),
        SettingField::<SharedString>::dropdown(
            options,
            move |_| current.clone(),
            move |picked, cx| match picked.as_ref() {
                OTHER => pick(&state, &browsers, cx),
                AUTOMATIC => choose(&state, &browsers, None, cx),
                _ => {
                    let installed = &browsers.read(cx).installed;
                    let path = installed
                        .iter()
                        .find(|browser| value(&browser.path) == picked)
                        .map(|browser| browser.path.clone());
                    // One that is not installed there is only listed while it is chosen.
                    if path.is_some() {
                        choose(&state, &browsers, path, cx);
                    }
                }
            },
        ),
    )
    .description(help.join(" "))
    // The names may be long: the menu has the whole width, under the help.
    .layout(Axis::Vertical)
}

fn choose(
    state: &Entity<AppState>,
    browsers: &Entity<Browsers>,
    path: Option<PathBuf>,
    cx: &mut App,
) {
    let kind = match path {
        Some(_) => EngineKind::Chromium,
        None => EngineKind::Auto,
    };
    browsers.update(cx, |browsers, _| browsers.refused = false);
    state.update(cx, |state, cx| state.set_engine(kind, path, cx));
    cx.refresh_windows();
}

/// Asks the OS for a browser that is not in the list.
fn pick(state: &Entity<AppState>, browsers: &Entity<Browsers>, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let (state, browsers) = (state.clone(), browsers.clone());
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let Some(picked) = paths.first() else {
            return;
        };
        let program = locate::program_of(picked);
        cx.update(|cx| match program {
            Some(program) => choose(&state, &browsers, Some(program), cx),
            None => {
                browsers.update(cx, |browsers, _| browsers.refused = true);
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed() -> Vec<InstalledBrowser> {
        vec![
            InstalledBrowser {
                name: "Google Chrome",
                path: "/apps/chrome".into(),
            },
            InstalledBrowser {
                name: "Brave",
                path: "/apps/brave".into(),
            },
        ]
    }

    #[test]
    fn what_is_shown_is_the_browser_that_starts() {
        let shown = |kind, path: Option<&str>, windows| {
            let engine = Engine {
                kind,
                browser_path: path.map(PathBuf::from),
            };
            chosen(&engine, &installed(), windows)
        };
        let brave = Some(PathBuf::from("/apps/brave"));
        for kind in [EngineKind::Auto, EngineKind::Chromium] {
            assert_eq!(shown(kind, None, false), None);
            assert_eq!(shown(kind, Some("/apps/brave"), false), brave);
        }
        assert_eq!(shown(EngineKind::Auto, Some("/apps/brave"), true), None);
        assert_eq!(
            shown(EngineKind::Chromium, Some("/apps/brave"), true),
            brave
        );
        assert_eq!(
            shown(EngineKind::Chromium, None, true),
            Some(PathBuf::from("/apps/chrome"))
        );
    }

    #[test]
    fn a_browser_from_elsewhere_is_listed_while_it_is_chosen() {
        let values = |chosen: Option<&str>| -> Vec<String> {
            options(chosen.map(Path::new), &installed(), false)
                .into_iter()
                .map(|(value, _)| value.to_string())
                .collect()
        };
        let usual = [AUTOMATIC, "/apps/chrome", "/apps/brave", OTHER];
        assert_eq!(values(None), usual);
        assert_eq!(values(Some("/apps/brave")), usual);
        assert_eq!(
            values(Some("/opt/vivaldi")),
            [
                AUTOMATIC,
                "/apps/chrome",
                "/apps/brave",
                "/opt/vivaldi",
                OTHER
            ]
        );
    }
}

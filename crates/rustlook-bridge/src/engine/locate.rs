//! Finding a Chromium browser on the machine.
//!
//! The order is Chrome, Edge, Chromium, Brave. A path from the configuration wins over the
//! search. Whatever is found runs with Rustlook's own profile, never the user's.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::error::BridgeError;

/// The OS families that differ in where browsers live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Macos,
    Windows,
}

impl Platform {
    pub fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Macos
        } else {
            Platform::Linux
        }
    }
}

/// Executable names looked up in `PATH` on Linux, in order of preference.
const LINUX_NAMES: [&str; 10] = [
    "google-chrome",
    "google-chrome-stable",
    "microsoft-edge",
    "microsoft-edge-stable",
    "chromium",
    "chromium-browser",
    "brave-browser",
    "brave-browser-stable",
    "brave",
    "chrome",
];

/// Paths inside an `Applications` folder on macOS, in order of preference.
const MACOS_APPS: [&str; 4] = [
    "Google Chrome.app/Contents/MacOS/Google Chrome",
    "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "Chromium.app/Contents/MacOS/Chromium",
    "Brave Browser.app/Contents/MacOS/Brave Browser",
];

/// Paths under a program folder on Windows, in order of preference.
const WINDOWS_PROGRAMS: [&str; 4] = [
    r"Google\Chrome\Application\chrome.exe",
    r"Microsoft\Edge\Application\msedge.exe",
    r"Chromium\Application\chrome.exe",
    r"BraveSoftware\Brave-Browser\Application\brave.exe",
];

/// What the search needs to know about the machine.
pub struct Environment<'a> {
    pub platform: Platform,
    /// The value of `PATH`.
    pub path: &'a OsStr,
    pub home: Option<&'a Path>,
    /// On Windows: `%ProgramFiles%`, `%ProgramFiles(x86)%` and `%LocalAppData%`.
    pub program_roots: Vec<PathBuf>,
    pub is_file: &'a dyn Fn(&Path) -> bool,
}

/// Every place a browser may be, in order of preference.
fn candidates(environment: &Environment<'_>) -> Vec<PathBuf> {
    match environment.platform {
        Platform::Linux => LINUX_NAMES
            .iter()
            .flat_map(|name| {
                std::env::split_paths(environment.path).map(move |directory| directory.join(name))
            })
            .collect(),
        Platform::Macos => {
            let roots = std::iter::once(PathBuf::from("/Applications"))
                .chain(environment.home.map(|home| home.join("Applications")))
                .collect::<Vec<_>>();
            MACOS_APPS
                .iter()
                .flat_map(|app| roots.iter().map(move |root| root.join(app)))
                .collect()
        }
        Platform::Windows => WINDOWS_PROGRAMS
            .iter()
            .flat_map(|program| {
                environment
                    .program_roots
                    .iter()
                    .map(move |root| root.join(program))
            })
            .collect(),
    }
}

/// The browser to start: `configured` when given, else the first one installed.
pub fn find_browser(
    configured: Option<&Path>,
    environment: &Environment<'_>,
) -> Result<PathBuf, BridgeError> {
    if let Some(path) = configured {
        return if (environment.is_file)(path) {
            Ok(path.to_path_buf())
        } else {
            Err(BridgeError::NoEngine(format!(
                "the configured browser {} does not exist",
                path.display()
            )))
        };
    }
    candidates(environment)
        .into_iter()
        .find(|candidate| (environment.is_file)(candidate))
        .ok_or_else(|| {
            BridgeError::NoEngine(
                "no Chromium browser found (looked for Chrome, Edge, Chromium and Brave); \
                 install one or set its path in the configuration"
                    .into(),
            )
        })
}

/// [`find_browser`] on this machine.
pub fn find_installed_browser(configured: Option<&Path>) -> Result<PathBuf, BridgeError> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let program_roots = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    find_browser(
        configured,
        &Environment {
            platform: Platform::current(),
            path: &path,
            home: home.as_deref(),
            program_roots,
            is_file: &|path| path.is_file(),
        },
    )
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn environment<'a>(
        platform: Platform,
        path: &'a OsStr,
        is_file: &'a dyn Fn(&Path) -> bool,
    ) -> Environment<'a> {
        Environment {
            platform,
            path,
            home: Some(Path::new("/home/ada")),
            program_roots: vec![
                PathBuf::from(r"C:\Program Files"),
                PathBuf::from(r"C:\Users\ada\AppData\Local"),
            ],
            is_file,
        }
    }

    fn joined(directories: &[&str]) -> OsString {
        std::env::join_paths(directories).unwrap()
    }

    #[test]
    fn linux_prefers_chrome_over_chromium_whatever_the_path_order() {
        let path = joined(&["/snap/bin", "/usr/bin"]);
        let installed = |candidate: &Path| {
            candidate == Path::new("/snap/bin/chromium")
                || candidate == Path::new("/usr/bin/google-chrome")
        };
        let found = find_browser(None, &environment(Platform::Linux, &path, &installed)).unwrap();
        assert_eq!(found, Path::new("/usr/bin/google-chrome"));
    }

    #[test]
    fn linux_falls_back_to_edge_chromium_then_brave() {
        let path = joined(&["/usr/bin"]);
        for (installed, expected) in [
            (
                vec!["microsoft-edge", "chromium", "brave-browser"],
                "microsoft-edge",
            ),
            (vec!["chromium", "brave-browser"], "chromium"),
            (vec!["brave-browser"], "brave-browser"),
        ] {
            let is_file = |candidate: &Path| {
                installed
                    .iter()
                    .any(|name| candidate == Path::new("/usr/bin").join(name))
            };
            let found = find_browser(None, &environment(Platform::Linux, &path, &is_file)).unwrap();
            assert_eq!(found, Path::new("/usr/bin").join(expected));
        }
    }

    #[test]
    fn macos_looks_in_both_applications_folders() {
        let path = OsString::new();
        let user_edge =
            Path::new("/home/ada/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge");
        let system_brave =
            Path::new("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser");
        let installed = |candidate: &Path| candidate == user_edge || candidate == system_brave;
        let found = find_browser(None, &environment(Platform::Macos, &path, &installed)).unwrap();
        assert_eq!(found, user_edge);
    }

    #[test]
    fn windows_looks_under_the_program_folders() {
        let path = OsString::new();
        let edge =
            PathBuf::from(r"C:\Program Files").join(r"Microsoft\Edge\Application\msedge.exe");
        let installed = |candidate: &Path| candidate == edge;
        let found = find_browser(None, &environment(Platform::Windows, &path, &installed)).unwrap();
        assert_eq!(found, edge);
    }

    #[test]
    fn a_configured_path_wins_and_must_exist() {
        let path = joined(&["/usr/bin"]);
        let everything = |_: &Path| true;
        let configured = Path::new("/opt/browser/chrome");
        let found = find_browser(
            Some(configured),
            &environment(Platform::Linux, &path, &everything),
        )
        .unwrap();
        assert_eq!(found, configured);

        let nothing = |_: &Path| false;
        let error = find_browser(
            Some(configured),
            &environment(Platform::Linux, &path, &nothing),
        )
        .unwrap_err();
        assert!(
            matches!(&error, BridgeError::NoEngine(text) if text.contains("/opt/browser/chrome")),
            "{error}"
        );
    }

    #[test]
    fn no_browser_is_a_clear_error() {
        let path = joined(&["/usr/bin"]);
        let nothing = |_: &Path| false;
        for platform in [Platform::Linux, Platform::Macos, Platform::Windows] {
            let error = find_browser(None, &environment(platform, &path, &nothing)).unwrap_err();
            assert!(
                matches!(&error, BridgeError::NoEngine(text) if text.contains("Chrome")),
                "{error}"
            );
        }
    }
}

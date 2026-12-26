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

/// Browsers and the names of their executables in `PATH` on Linux, in order of preference.
const LINUX_NAMES: [(&str, &str); 10] = [
    ("Google Chrome", "google-chrome"),
    ("Google Chrome", "google-chrome-stable"),
    ("Microsoft Edge", "microsoft-edge"),
    ("Microsoft Edge", "microsoft-edge-stable"),
    ("Chromium", "chromium"),
    ("Chromium", "chromium-browser"),
    ("Brave", "brave-browser"),
    ("Brave", "brave-browser-stable"),
    ("Brave", "brave"),
    ("Google Chrome", "chrome"),
];

/// Browsers and their paths inside an `Applications` folder on macOS, in order of preference.
const MACOS_APPS: [(&str, &str); 4] = [
    (
        "Google Chrome",
        "Google Chrome.app/Contents/MacOS/Google Chrome",
    ),
    (
        "Microsoft Edge",
        "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ),
    ("Chromium", "Chromium.app/Contents/MacOS/Chromium"),
    ("Brave", "Brave Browser.app/Contents/MacOS/Brave Browser"),
];

/// Browsers and their paths under a program folder on Windows, in order of preference.
const WINDOWS_PROGRAMS: [(&str, &str); 4] = [
    ("Google Chrome", r"Google\Chrome\Application\chrome.exe"),
    ("Microsoft Edge", r"Microsoft\Edge\Application\msedge.exe"),
    ("Chromium", r"Chromium\Application\chrome.exe"),
    (
        "Brave",
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
    ),
];

/// A Chromium browser found on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledBrowser {
    /// The name its users know it by.
    pub name: &'static str,
    /// The program to start.
    pub path: PathBuf,
}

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
fn candidates(environment: &Environment<'_>) -> Vec<InstalledBrowser> {
    let (programs, roots): (&[(&'static str, &str)], Vec<PathBuf>) = match environment.platform {
        Platform::Linux => (
            &LINUX_NAMES,
            std::env::split_paths(environment.path).collect(),
        ),
        Platform::Macos => (
            &MACOS_APPS,
            std::iter::once(PathBuf::from("/Applications"))
                .chain(environment.home.map(|home| home.join("Applications")))
                .collect(),
        ),
        Platform::Windows => (&WINDOWS_PROGRAMS, environment.program_roots.clone()),
    };
    programs
        .iter()
        .flat_map(|(name, program)| {
            roots.iter().map(move |root| InstalledBrowser {
                name,
                path: root.join(program),
            })
        })
        .collect()
}

/// The browsers installed, each once, in order of preference: the first one is the one
/// [`find_browser`] gives when none is configured.
pub fn browsers(environment: &Environment<'_>) -> Vec<InstalledBrowser> {
    let mut found: Vec<InstalledBrowser> = Vec::new();
    for candidate in candidates(environment) {
        if !found.iter().any(|known| known.name == candidate.name)
            && (environment.is_file)(&candidate.path)
        {
            found.push(candidate);
        }
    }
    found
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
        .find(|candidate| (environment.is_file)(&candidate.path))
        .map(|browser| browser.path)
        .ok_or_else(|| {
            BridgeError::NoEngine(
                "no Chromium browser found (looked for Chrome, Edge, Chromium and Brave); \
                 install one or set its path in the configuration"
                    .into(),
            )
        })
}

/// Runs a search on this machine.
fn on_this_machine<T>(search: impl FnOnce(&Environment<'_>) -> T) -> T {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let program_roots = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    search(&Environment {
        platform: Platform::current(),
        path: &path,
        home: home.as_deref(),
        program_roots,
        is_file: &|path| path.is_file(),
    })
}

/// [`find_browser`] on this machine.
pub fn find_installed_browser(configured: Option<&Path>) -> Result<PathBuf, BridgeError> {
    on_this_machine(|environment| find_browser(configured, environment))
}

/// [`browsers`] on this machine.
pub fn installed_browsers() -> Vec<InstalledBrowser> {
    on_this_machine(browsers)
}

/// The program behind what the user picked: the file itself, or the one inside a macOS
/// application, which the file dialog shows as a single file. `None` when it cannot be run.
pub fn program_of(picked: &Path) -> Option<PathBuf> {
    let program = if picked.extension().is_some_and(|it| it == "app") {
        picked.join("Contents/MacOS").join(picked.file_stem()?)
    } else {
        picked.to_path_buf()
    };
    is_program(&program).then_some(program)
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.metadata()
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|it| it.eq_ignore_ascii_case("exe"))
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
    fn each_installed_browser_is_listed_once_the_preferred_one_first() {
        let path = joined(&["/snap/bin", "/usr/bin"]);
        let installed = |candidate: &Path| {
            [
                "/snap/bin/chromium",
                "/usr/bin/chromium",
                "/usr/bin/google-chrome",
                "/usr/bin/google-chrome-stable",
            ]
            .iter()
            .any(|known| candidate == Path::new(known))
        };
        let environment = environment(Platform::Linux, &path, &installed);
        let found = browsers(&environment);
        let names: Vec<_> = found.iter().map(|browser| browser.name).collect();
        assert_eq!(names, ["Google Chrome", "Chromium"]);
        assert_eq!(found[0].path, find_browser(None, &environment).unwrap());
        assert_eq!(found[1].path, Path::new("/snap/bin/chromium"));
    }

    #[cfg(unix)]
    #[test]
    fn a_picked_application_gives_the_program_inside_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let app = folder.path().join("Vivaldi.app");
        let program = app.join("Contents/MacOS/Vivaldi");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        assert_eq!(program_of(&program), None, "a file that cannot be run");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(program_of(&app).as_deref(), Some(program.as_path()));
        assert_eq!(program_of(&program).as_deref(), Some(program.as_path()));
        assert_eq!(program_of(folder.path()), None);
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

//! Where Rustlook keeps its files on each OS.

use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::APP_NAME;

/// Puts every Rustlook folder under one root, for development and tests.
pub const HOME_VARIABLE: &str = "RUSTLOOK_HOME";

const DATABASE_FILE: &str = "cache.sqlite3";
const CONFIG_FILE: &str = "config.toml";
const BROWSER_PROFILE_DIR: &str = "browser-profile";
const LOG_DIR: &str = "logs";

/// The folders of one Rustlook installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    data_dir: PathBuf,
    config_dir: PathBuf,
}

impl AppPaths {
    /// The standard folders of the OS, or the ones under `RUSTLOOK_HOME` when it is set.
    /// `None` when the OS gives no home folder.
    pub fn detect() -> Option<Self> {
        match std::env::var_os(HOME_VARIABLE).filter(|value| !value.is_empty()) {
            Some(root) => Some(Self::under(Path::new(&root))),
            None => ProjectDirs::from("", "", APP_NAME).map(|dirs| AppPaths {
                data_dir: dirs.data_local_dir().to_path_buf(),
                config_dir: dirs.config_dir().to_path_buf(),
            }),
        }
    }

    /// Everything under `root`: `root/data` and `root/config`.
    pub fn under(root: &Path) -> Self {
        AppPaths {
            data_dir: root.join("data"),
            config_dir: root.join("config"),
        }
    }

    /// Cache database, browser profile and logs. Local to the machine, never roamed.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// The SQLite cache.
    pub fn database(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE)
    }

    /// The user's settings.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE)
    }

    /// The profile of the web engine Rustlook drives. It holds the Microsoft session, is used
    /// by nothing else, and is never the user's everyday browser profile.
    pub fn browser_profile(&self) -> PathBuf {
        self.data_dir.join(BROWSER_PROFILE_DIR)
    }

    /// Where downloaded attachments are kept.
    pub fn attachments_dir(&self) -> PathBuf {
        self.data_dir.join("attachments")
    }

    /// What Rustlook keeps for AI agents: the token of the MCP server, and the empty folder
    /// they are started in.
    pub fn agents_dir(&self) -> PathBuf {
        self.data_dir.join("agents")
    }

    pub fn log_dir(&self) -> PathBuf {
        self.data_dir.join(LOG_DIR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_sits_under_the_given_root() {
        let root = Path::new("root");
        let paths = AppPaths::under(root);
        for path in [
            paths.database(),
            paths.config_file(),
            paths.browser_profile(),
            paths.log_dir(),
        ] {
            assert!(path.starts_with(root), "{}", path.display());
        }
        assert_eq!(paths.database(), root.join("data").join("cache.sqlite3"));
        assert_eq!(paths.config_file(), root.join("config").join("config.toml"));
    }

    #[test]
    fn the_browser_profile_is_a_folder_of_its_own_in_the_data_folder() {
        let paths = AppPaths::under(Path::new("root"));
        let profile = paths.browser_profile();
        assert!(profile.starts_with(paths.data_dir()));
        assert_ne!(profile, paths.data_dir());
    }

    #[test]
    fn the_os_folders_are_named_after_the_app() {
        // Not through `detect`: the developer may have RUSTLOOK_HOME set.
        let Some(dirs) = ProjectDirs::from("", "", APP_NAME) else {
            return;
        };
        let data = dirs.data_local_dir().to_string_lossy().to_lowercase();
        assert!(data.contains("rustlook"), "{data}");
    }
}

//! Where Rustlook keeps its files on each OS.

use std::io;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::APP_NAME;

/// Puts every Rustlook folder under one root, for development and tests.
pub const HOME_VARIABLE: &str = "RUSTLOOK_HOME";

const DATABASE_FILE: &str = "cache.sqlite3";
const CONFIG_FILE: &str = "config.toml";
const BROWSER_PROFILE_DIR: &str = "browser-profile";
const LOG_DIR: &str = "logs";
const MAILBOXES_DIR: &str = "mailboxes";
/// In the folder of a mailbox the user removed, until the folder itself is gone.
const REMOVED_FILE: &str = "removed";
/// The mailbox Rustlook started with. Its files are in the data folder itself.
pub const FIRST_MAILBOX: u32 = 1;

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

    /// The same settings with the cache, the browser profile and the attachments of one
    /// mailbox. Those added beside the first one each have a folder, named by a number: the
    /// address is only known once the user has signed in, and may change.
    pub fn of_mailbox(&self, number: u32) -> AppPaths {
        if number == FIRST_MAILBOX {
            return self.clone();
        }
        AppPaths {
            data_dir: self.data_dir.join(MAILBOXES_DIR).join(number.to_string()),
            config_dir: self.config_dir.clone(),
        }
    }

    /// The numbers of the mailboxes added beside the first one, in the order they were added.
    pub fn added_mailboxes(&self) -> Vec<u32> {
        let mut numbers: Vec<u32> = std::fs::read_dir(self.data_dir.join(MAILBOXES_DIR))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .filter(|number| *number > FIRST_MAILBOX)
            .collect();
        numbers.sort_unstable();
        numbers
    }

    /// Makes the folder of one more mailbox, and gives its number.
    pub fn add_mailbox(&self) -> io::Result<u32> {
        let number = self
            .added_mailboxes()
            .last()
            .map_or(FIRST_MAILBOX, |last| *last)
            + 1;
        create_private_dir(self.of_mailbox(number).data_dir())?;
        Ok(number)
    }

    /// Notes that the user removed this mailbox, so that it never comes back even if its
    /// folder cannot be deleted before the next start.
    pub fn mark_removed(&self, number: u32) -> io::Result<()> {
        if number == FIRST_MAILBOX {
            return Err(io::Error::other("the first mailbox stays"));
        }
        std::fs::write(self.of_mailbox(number).data_dir().join(REMOVED_FILE), "")
    }

    pub fn is_removed(&self, number: u32) -> bool {
        number != FIRST_MAILBOX
            && self
                .of_mailbox(number)
                .data_dir()
                .join(REMOVED_FILE)
                .exists()
    }

    /// Deletes the folder of a mailbox marked as removed. The mark goes last: what could not
    /// be deleted now is deleted at the next start.
    pub fn delete_removed(&self, number: u32) -> io::Result<()> {
        if !self.is_removed(number) {
            return Err(io::Error::other("the mailbox was not removed"));
        }
        let folder = self.of_mailbox(number).data_dir;
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            if entry.file_name() == REMOVED_FILE {
                continue;
            }
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
        std::fs::remove_dir_all(folder)
    }
}

/// The folder holds mail and a session: on Unix only the user may enter it.
fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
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
    fn the_first_mailbox_stays_where_it_always_was() {
        let paths = AppPaths::under(Path::new("root"));
        assert_eq!(paths.of_mailbox(FIRST_MAILBOX), paths);
        let second = paths.of_mailbox(2);
        assert!(second.database().starts_with(paths.data_dir()));
        assert_ne!(second.database(), paths.database());
        assert_ne!(second.browser_profile(), paths.browser_profile());
        assert_ne!(second.attachments_dir(), paths.attachments_dir());
        assert_eq!(second.config_file(), paths.config_file(), "shared");
    }

    #[cfg(unix)]
    #[test]
    fn a_mailbox_that_is_only_deleted_in_part_stays_removed() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::under(root.path());
        let number = paths.add_mailbox().unwrap();
        let held = paths.of_mailbox(number).data_dir.join("held");
        std::fs::create_dir(&held).unwrap();
        std::fs::write(held.join("file"), "in use").unwrap();
        let allow = |mode| {
            std::fs::set_permissions(&held, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        paths.mark_removed(number).unwrap();
        allow(0o500);
        let deleted = paths.delete_removed(number);
        allow(0o700);
        assert!(deleted.is_err());
        assert!(paths.is_removed(number), "the next start deletes the rest");
        paths.delete_removed(number).unwrap();
        assert!(paths.added_mailboxes().is_empty());
    }

    #[test]
    fn mailboxes_are_added_and_removed_without_touching_the_others() {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::under(root.path());
        assert!(paths.added_mailboxes().is_empty());
        assert_eq!(paths.add_mailbox().unwrap(), 2);
        assert_eq!(paths.add_mailbox().unwrap(), 3);
        std::fs::create_dir(paths.data_dir().join("mailboxes/notes")).unwrap();
        for number in [1, 2, 3] {
            std::fs::write(paths.of_mailbox(number).database(), "mail").unwrap();
        }
        std::fs::create_dir(paths.of_mailbox(2).browser_profile()).unwrap();

        assert!(paths.delete_removed(2).is_err(), "nobody removed it");
        assert!(paths.of_mailbox(2).database().exists());
        paths.mark_removed(2).unwrap();
        assert!(paths.is_removed(2));
        assert_eq!(
            paths.add_mailbox().unwrap(),
            4,
            "its number is not free yet"
        );
        paths.delete_removed(2).unwrap();
        assert_eq!(paths.added_mailboxes(), [3, 4]);
        assert!(paths.of_mailbox(3).database().exists());

        assert!(paths.mark_removed(FIRST_MAILBOX).is_err());
        assert!(paths.delete_removed(FIRST_MAILBOX).is_err());
        assert!(paths.database().exists());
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

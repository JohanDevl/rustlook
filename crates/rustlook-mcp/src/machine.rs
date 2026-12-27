//! Where the programs and the settings of this user are.

use std::path::{Path, PathBuf};

/// The computer as Rustlook sees it: the home folder, and the folders programs are in.
#[derive(Debug, Clone)]
pub struct Machine {
    pub home: PathBuf,
    pub programs: Vec<PathBuf>,
}

impl Machine {
    /// This computer. `None` when the OS gives no home folder.
    ///
    /// An app started from the desktop often gets a `PATH` without the folders a terminal
    /// has, so the usual ones of the installers of agents are looked in too.
    pub fn detect() -> Option<Self> {
        let home = PathBuf::from(
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .filter(|home| !home.is_empty())?,
        );
        let mut programs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default();
        programs.extend(
            [
                ".local/bin",
                ".claude/local",
                ".bun/bin",
                ".volta/bin",
                ".npm-global/bin",
                ".cargo/bin",
            ]
            .map(|folder| home.join(folder)),
        );
        if cfg!(windows) {
            programs.extend(
                std::env::var_os("APPDATA").map(|roaming| PathBuf::from(roaming).join("npm")),
            );
        } else {
            programs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
            programs.extend(node_versions(&home));
        }
        // A relative entry would find programs in the folder Rustlook was started from.
        programs.retain(|folder| folder.is_absolute());
        let mut seen = std::collections::HashSet::new();
        programs.retain(|folder| seen.insert(folder.clone()));
        Some(Machine { home, programs })
    }

    /// The program called `name`, in the first folder that has it.
    pub fn program(&self, name: &str) -> Option<PathBuf> {
        let extensions: &[&str] = if cfg!(windows) {
            &[".exe", ".cmd"]
        } else {
            &[""]
        };
        self.programs.iter().find_map(|folder| {
            extensions
                .iter()
                .map(|extension| folder.join(format!("{name}{extension}")))
                .find(|path| runs(path))
        })
    }
}

/// The folders of the versions of Node.js that nvm installed, the newest names first.
fn node_versions(home: &Path) -> Vec<PathBuf> {
    let versions = std::fs::read_dir(home.join(".nvm/versions/node"));
    let mut folders: Vec<PathBuf> = versions
        .into_iter()
        .flatten()
        .flatten()
        .map(|version| version.path().join("bin"))
        .collect();
    folders.sort();
    folders.reverse();
    folders
}

fn runs(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

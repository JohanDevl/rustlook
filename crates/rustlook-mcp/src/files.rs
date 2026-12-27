//! Writing the files that hold the token: whole or not at all, and for this user alone.
//!
//! Adapted from rusty-teams (MIT, see `LICENSE-rusty-teams`).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// Replaces `path` in one step, following it when it is a link. With `keep_first`, what was
/// there before Rustlook first wrote to it stays beside it, with that suffix.
pub fn replace(path: &Path, contents: &str, keep_first: Option<&str>) -> io::Result<()> {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = resolved.as_path();
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if let Some(suffix) = keep_first
        && path.exists()
    {
        let backup = sibling(path, "", suffix);
        if fs::symlink_metadata(&backup).is_err() {
            create_private(&backup)?.write_all(&fs::read(path)?)?;
        }
    }
    let temporary = sibling(path, ".", ".rustlook.tmp");
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let written = create_private(&temporary)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        _ = fs::remove_file(&temporary);
    }
    written
}

fn sibling(path: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let mut name = OsString::from(prefix);
    name.push(path.file_name().unwrap_or_default());
    name.push(suffix);
    path.with_file_name(name)
}

/// A new file only this user may read. Fails when anything, even a link, is there already.
fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

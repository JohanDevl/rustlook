//! The secret agents show to the server. It has a file of its own, for this user alone: the
//! cache holds no secret, and `config.toml` is a file people share.

use std::io;
use std::path::{Path, PathBuf};

use crate::files;

/// `bytes` random bytes from the OS, in hexadecimal.
pub fn random_hex(bytes: usize) -> io::Result<String> {
    let mut random = vec![0_u8; bytes];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[derive(Debug, Clone)]
pub struct TokenFile {
    path: PathBuf,
}

impl TokenFile {
    const BYTES: usize = 32;

    /// The token kept in `folder`.
    pub fn in_folder(folder: &Path) -> Self {
        TokenFile {
            path: folder.join("mcp-token"),
        }
    }

    /// The token, made on the first call.
    pub fn load_or_create(&self) -> io::Result<String> {
        match std::fs::read_to_string(&self.path) {
            Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
            Ok(_) => self.renew(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.renew(),
            Err(error) => Err(error),
        }
    }

    /// Another token: the agents set up with the one before are locked out.
    pub fn renew(&self) -> io::Result<String> {
        let token = random_hex(Self::BYTES)?;
        files::replace(&self.path, &token, None)?;
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_stays_until_it_is_renewed() {
        let folder = tempfile::tempdir().unwrap();
        let file = TokenFile::in_folder(&folder.path().join("agents"));
        let first = file.load_or_create().unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(file.load_or_create().unwrap(), first);
        let second = file.renew().unwrap();
        assert_ne!(second, first);
        assert_eq!(file.load_or_create().unwrap(), second);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_reads_the_token() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let file = TokenFile::in_folder(folder.path());
        file.load_or_create().unwrap();
        let mode = std::fs::metadata(&file.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

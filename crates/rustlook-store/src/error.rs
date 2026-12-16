pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cannot prepare the data folder {path}: {source}")]
    DataDirectory {
        path: String,
        source: std::io::Error,
    },
    /// The cache was written by a newer Rustlook: it is left untouched.
    #[error("the cache has schema version {found}, this build supports up to {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("the database lock is poisoned")]
    Poisoned,
    #[error("folder {0} is not in the cache")]
    UnknownFolder(i64),
}

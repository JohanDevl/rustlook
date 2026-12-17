//! The photos of people, kept so that a name is drawn with its face without asking the
//! server each time.

use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::store::Store;

/// What the cache knows of the photo of one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedPhoto {
    /// The picture, `None` when the person has no photo.
    pub data: Option<Vec<u8>>,
    /// When it was asked for, in Unix seconds.
    pub fetched_at: i64,
}

fn key(address: &str) -> String {
    address.trim().to_lowercase()
}

impl Store {
    /// What is known of the photo of `address`, `None` when it was never asked for.
    pub fn photo(&self, account_id: i64, address: &str) -> Result<Option<CachedPhoto>> {
        Ok(self
            .lock()?
            .query_row(
                "SELECT data, fetched_at FROM photos WHERE account_id = ?1 AND address = ?2",
                params![account_id, key(address)],
                |row| {
                    Ok(CachedPhoto {
                        data: row.get(0)?,
                        fetched_at: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Records the photo of `address`, or that there is none.
    pub fn set_photo(
        &self,
        account_id: i64,
        address: &str,
        data: Option<&[u8]>,
        fetched_at: i64,
    ) -> Result<()> {
        self.lock()?.execute(
            "INSERT INTO photos (account_id, address, data, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (account_id, address) DO UPDATE SET data = ?3, fetched_at = ?4",
            params![account_id, key(address), data, fetched_at],
        )?;
        Ok(())
    }
}

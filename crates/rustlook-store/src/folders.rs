use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::Result;
use crate::models::{Folder, FolderKind, NewFolder};
use crate::store::Store;

const COLUMNS: &str = "id, account_id, remote_id, parent_remote_id, name, kind, total_count, \
                       unread_count, position, sync_cursor, synced_at";

fn folder_from(row: &Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        account_id: row.get(1)?,
        remote_id: row.get(2)?,
        parent_remote_id: row.get(3)?,
        name: row.get(4)?,
        kind: FolderKind::parse(&row.get::<_, String>(5)?),
        total_count: row.get(6)?,
        unread_count: row.get(7)?,
        position: row.get(8)?,
        sync_cursor: row.get(9)?,
        synced_at: row.get(10)?,
    })
}

fn folders_of(connection: &Connection, account_id: i64) -> Result<Vec<Folder>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM folders WHERE account_id = ?1 ORDER BY position, id"
    ))?;
    let folders = statement
        .query_map([account_id], folder_from)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(folders)
}

impl Store {
    /// Makes the cached folders of the account match `folders`, in that order. A folder the
    /// server no longer lists goes away with its messages; the sync state of the others stays.
    pub fn replace_folders(&self, account_id: i64, folders: &[NewFolder]) -> Result<Vec<Folder>> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        {
            let mut upsert = transaction.prepare(
                "INSERT INTO folders (account_id, remote_id, parent_remote_id, name, kind,
                                      total_count, unread_count, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (account_id, remote_id) DO UPDATE SET
                     parent_remote_id = excluded.parent_remote_id,
                     name = excluded.name,
                     kind = excluded.kind,
                     total_count = excluded.total_count,
                     unread_count = excluded.unread_count,
                     position = excluded.position",
            )?;
            for (position, folder) in folders.iter().enumerate() {
                upsert.execute(params![
                    account_id,
                    folder.remote_id,
                    folder.parent_remote_id,
                    folder.name,
                    folder.kind.as_str(),
                    folder.total_count,
                    folder.unread_count,
                    position as i64,
                ])?;
            }
            let existing: Vec<(i64, String)> = transaction
                .prepare("SELECT id, remote_id FROM folders WHERE account_id = ?1")?
                .query_map([account_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, remote_id) in existing {
                if folders.iter().any(|folder| folder.remote_id == remote_id) {
                    continue;
                }
                // The index is kept by the store, so the cascade does not reach it.
                transaction.execute(
                    "DELETE FROM messages_fts WHERE rowid IN
                         (SELECT id FROM messages WHERE folder_id = ?1)",
                    [id],
                )?;
                transaction.execute("DELETE FROM folders WHERE id = ?1", [id])?;
            }
        }
        let folders = folders_of(&transaction, account_id)?;
        transaction.commit()?;
        Ok(folders)
    }

    /// The folders of the account, in the order of the server.
    pub fn folders(&self, account_id: i64) -> Result<Vec<Folder>> {
        folders_of(&*self.lock()?, account_id)
    }

    pub fn folder(&self, id: i64) -> Result<Option<Folder>> {
        Ok(self
            .lock()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM folders WHERE id = ?1"),
                [id],
                folder_from,
            )
            .optional()?)
    }

    /// The inbox, the sent items... of the account. For `Custom`, the first custom folder.
    pub fn folder_by_kind(&self, account_id: i64, kind: FolderKind) -> Result<Option<Folder>> {
        Ok(self
            .lock()?
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM folders WHERE account_id = ?1 AND kind = ?2
                     ORDER BY position, id LIMIT 1"
                ),
                params![account_id, kind.as_str()],
                folder_from,
            )
            .optional()?)
    }

    pub fn folder_by_remote_id(&self, account_id: i64, remote_id: &str) -> Result<Option<Folder>> {
        Ok(self
            .lock()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM folders WHERE account_id = ?1 AND remote_id = ?2"),
                params![account_id, remote_id],
                folder_from,
            )
            .optional()?)
    }

    /// Records where the sync of the folder stands.
    pub fn set_folder_sync(
        &self,
        folder_id: i64,
        cursor: Option<&str>,
        synced_at: i64,
    ) -> Result<()> {
        self.lock()?.execute(
            "UPDATE folders SET sync_cursor = ?2, synced_at = ?3 WHERE id = ?1",
            params![folder_id, cursor, synced_at],
        )?;
        Ok(())
    }

    pub fn set_folder_counts(&self, folder_id: i64, total: i64, unread: i64) -> Result<()> {
        self.lock()?.execute(
            "UPDATE folders SET total_count = ?2, unread_count = ?3 WHERE id = ?1",
            params![folder_id, total.max(0), unread.max(0)],
        )?;
        Ok(())
    }
}

/// Adds `total` and `unread` (which may be negative) to the counters of a folder.
pub(crate) fn adjust_counts(
    connection: &Connection,
    folder_id: i64,
    total: i64,
    unread: i64,
) -> Result<()> {
    connection.execute(
        "UPDATE folders SET total_count = max(0, total_count + ?2),
                            unread_count = max(0, unread_count + ?3)
         WHERE id = ?1",
        params![folder_id, total, unread],
    )?;
    Ok(())
}

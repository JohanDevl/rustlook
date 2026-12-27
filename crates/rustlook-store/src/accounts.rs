use rusqlite::{OptionalExtension, Row, params};

use crate::error::Result;
use crate::models::Account;
use crate::store::{Store, now_millis};

fn account_from(row: &Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        address: row.get(1)?,
        display_name: row.get(2)?,
        session_state: row.get(3)?,
    })
}

const COLUMNS: &str = "id, address, display_name, session_state";

impl Store {
    /// Adds the account or updates its display name. Addresses compare without case.
    pub fn upsert_account(&self, address: &str, display_name: &str) -> Result<Account> {
        let address = address.trim().to_lowercase();
        let connection = self.lock()?;
        connection.execute(
            "INSERT INTO accounts (address, display_name, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (address) DO UPDATE SET display_name = excluded.display_name",
            params![address, display_name, now_millis()],
        )?;
        Ok(connection.query_row(
            &format!("SELECT {COLUMNS} FROM accounts WHERE address = ?1"),
            [&address],
            account_from,
        )?)
    }

    /// Every account, oldest first.
    pub fn accounts(&self) -> Result<Vec<Account>> {
        let connection = self.lock()?;
        let mut statement =
            connection.prepare(&format!("SELECT {COLUMNS} FROM accounts ORDER BY id"))?;
        let accounts = statement
            .query_map([], account_from)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(accounts)
    }

    pub fn account(&self, id: i64) -> Result<Option<Account>> {
        Ok(self
            .lock()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM accounts WHERE id = ?1"),
                [id],
                account_from,
            )
            .optional()?)
    }

    /// Gives the account the address its mailbox has now.
    pub fn rename_account(&self, id: i64, address: &str, display_name: &str) -> Result<()> {
        self.lock()?.execute(
            "UPDATE accounts SET address = ?2, display_name = ?3 WHERE id = ?1",
            params![id, address.trim().to_lowercase(), display_name],
        )?;
        Ok(())
    }

    /// Remembers the session state, so the UI can show it before the engine starts.
    pub fn set_session_state(&self, account_id: i64, state: &str) -> Result<()> {
        self.lock()?.execute(
            "UPDATE accounts SET session_state = ?2 WHERE id = ?1",
            params![account_id, state],
        )?;
        Ok(())
    }
}

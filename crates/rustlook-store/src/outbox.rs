use rusqlite::{OptionalExtension, Row, params};

use crate::error::Result;
use crate::models::{OutboxEntry, OutboxState};
use crate::store::{Store, now_millis};

const COLUMNS: &str = "id, account_id, kind, payload_json, state, attempts, last_error, \
                       created_at, next_attempt_at";

fn entry_from(row: &Row<'_>) -> rusqlite::Result<OutboxEntry> {
    Ok(OutboxEntry {
        id: row.get(0)?,
        account_id: row.get(1)?,
        kind: row.get(2)?,
        payload: row.get(3)?,
        state: OutboxState::parse(&row.get::<_, String>(4)?),
        attempts: row.get(5)?,
        last_error: row.get(6)?,
        created_at: row.get(7)?,
        next_attempt_at: row.get(8)?,
    })
}

impl Store {
    /// Queues a local action for the server. Actions are replayed in the order they were made.
    pub fn enqueue_outbox(&self, account_id: i64, kind: &str, payload: &str) -> Result<i64> {
        let connection = self.lock()?;
        connection.execute(
            "INSERT INTO outbox (account_id, kind, payload_json, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![account_id, kind, payload, now_millis()],
        )?;
        Ok(connection.last_insert_rowid())
    }

    /// Every queued action of the account, oldest first, failed ones included.
    pub fn outbox(&self, account_id: i64) -> Result<Vec<OutboxEntry>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(&format!(
            "SELECT {COLUMNS} FROM outbox WHERE account_id = ?1 ORDER BY id"
        ))?;
        let entries = statement
            .query_map([account_id], entry_from)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(entries)
    }

    /// The oldest action that may be sent now. `None` while that action waits for a retry:
    /// later actions do not overtake it, since they may depend on it.
    pub fn next_outbox(&self, account_id: i64, now: i64) -> Result<Option<OutboxEntry>> {
        let oldest = self
            .lock()?
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM outbox WHERE account_id = ?1 AND state = 'pending'
                     ORDER BY id LIMIT 1"
                ),
                [account_id],
                entry_from,
            )
            .optional()?;
        Ok(oldest.filter(|entry| entry.next_attempt_at.is_none_or(|at| at <= now)))
    }

    pub fn mark_outbox_in_flight(&self, id: i64) -> Result<()> {
        self.lock()?.execute(
            "UPDATE outbox SET state = 'in_flight', attempts = attempts + 1 WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// Puts the action back in the queue after a failure that may pass (offline, throttled).
    pub fn retry_outbox_later(&self, id: i64, error: &str, next_attempt_at: i64) -> Result<()> {
        self.lock()?.execute(
            "UPDATE outbox SET state = 'pending', last_error = ?2, next_attempt_at = ?3
             WHERE id = ?1",
            params![id, error, next_attempt_at],
        )?;
        Ok(())
    }

    /// Marks the action as refused by the server. It stays, for the UI to show, until removed.
    pub fn fail_outbox(&self, id: i64, error: &str) -> Result<()> {
        self.lock()?.execute(
            "UPDATE outbox SET state = 'failed', last_error = ?2 WHERE id = ?1",
            params![id, error],
        )?;
        Ok(())
    }

    /// Removes an action: the server took it, or the user dismissed its failure.
    pub fn remove_outbox(&self, id: i64) -> Result<()> {
        self.lock()?
            .execute("DELETE FROM outbox WHERE id = ?1", [id])?;
        Ok(())
    }

    /// After a restart nothing is in flight any more: those actions are sent again.
    pub fn reset_outbox_in_flight(&self, account_id: i64) -> Result<usize> {
        Ok(self.lock()?.execute(
            "UPDATE outbox SET state = 'pending' WHERE account_id = ?1 AND state = 'in_flight'",
            [account_id],
        )?)
    }

    /// How many actions still wait for the server, for the status bar.
    pub fn pending_outbox_count(&self, account_id: i64) -> Result<i64> {
        Ok(self.lock()?.query_row(
            "SELECT count(*) FROM outbox WHERE account_id = ?1 AND state != 'failed'",
            [account_id],
            |row| row.get(0),
        )?)
    }
}

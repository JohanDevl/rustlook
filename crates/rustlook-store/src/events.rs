//! The calendar: the events of the stretches of time that were read from the server.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::models::{Event, EventDetails};
use crate::store::Store;

/// The events that touch the time from ?2 to ?3. One without a length counts where it starts.
const TOUCHING: &str = "account_id = ?1 AND start_at < ?3 AND (end_at > ?2 OR start_at >= ?2)";

/// What the cache knows of a stretch of the calendar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CachedEvents {
    /// By start.
    pub events: Vec<Event>,
    /// When all of that stretch was read from the server, in Unix milliseconds. `None` when it
    /// never was: having no events then does not mean that there are none.
    pub fetched_at: Option<i64>,
}

impl Store {
    /// What the calendar has from `from` to `to`, as the server had it.
    pub fn events(&self, account_id: i64, from: i64, to: i64) -> Result<CachedEvents> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(&format!(
            "SELECT event_json FROM events WHERE {TOUCHING} ORDER BY start_at, end_at DESC, id"
        ))?;
        let events = statement
            .query_map(params![account_id, from, to], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .filter_map(|json| serde_json::from_str(json).ok())
            .collect();
        let fetched_at = connection.query_row(
            "SELECT MAX(fetched_at) FROM event_ranges
             WHERE account_id = ?1 AND start_at <= ?2 AND end_at >= ?3",
            params![account_id, from, to],
            |row| row.get(0),
        )?;
        Ok(CachedEvents { events, fetched_at })
    }

    /// Records what the server has from `from` to `to`: `events` take the place of all that
    /// was known there.
    pub fn replace_events(
        &self,
        account_id: i64,
        (from, to): (i64, i64),
        events: &[Event],
        fetched_at: i64,
    ) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            &format!("DELETE FROM events WHERE {TOUCHING}"),
            params![account_id, from, to],
        )?;
        for event in events {
            transaction.execute(
                "INSERT INTO events (account_id, remote_id, start_at, end_at, event_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    account_id,
                    event.remote_id,
                    event.start,
                    event.end,
                    serde_json::to_string(event).unwrap_or_default()
                ],
            )?;
        }
        transaction.execute(
            "DELETE FROM event_ranges WHERE account_id = ?1 AND start_at >= ?2 AND end_at <= ?3",
            params![account_id, from, to],
        )?;
        transaction.execute(
            "INSERT INTO event_ranges (account_id, start_at, end_at, fetched_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![account_id, from, to, fetched_at],
        )?;
        forget_lost_details(&transaction)?;
        transaction.commit()?;
        Ok(())
    }

    /// Drops the events that ended before `before`, in Unix milliseconds.
    pub fn purge_events_before(&self, before: i64) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let purged = transaction.execute("DELETE FROM events WHERE end_at < ?1", [before])?;
        transaction.execute("DELETE FROM event_ranges WHERE start_at < ?1", [before])?;
        forget_lost_details(&transaction)?;
        transaction.commit()?;
        Ok(purged)
    }

    /// Who attends an event and what it is about, as it was the last time it was opened.
    pub fn event_details(&self, account_id: i64, remote_id: &str) -> Result<Option<EventDetails>> {
        let json: Option<String> = self
            .lock()?
            .query_row(
                "SELECT details_json FROM event_details WHERE account_id = ?1 AND remote_id = ?2",
                params![account_id, remote_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub fn set_event_details(
        &self,
        account_id: i64,
        remote_id: &str,
        details: &EventDetails,
    ) -> Result<()> {
        self.lock()?.execute(
            "INSERT INTO event_details (account_id, remote_id, details_json) VALUES (?1, ?2, ?3)
             ON CONFLICT (account_id, remote_id) DO UPDATE SET details_json = ?3",
            params![
                account_id,
                remote_id,
                serde_json::to_string(details).unwrap_or_default()
            ],
        )?;
        Ok(())
    }
}

/// The details of an event go with it.
fn forget_lost_details(connection: &Connection) -> Result<()> {
    connection.execute(
        "DELETE FROM event_details WHERE NOT EXISTS (
             SELECT 1 FROM events
             WHERE events.account_id = event_details.account_id
               AND events.remote_id = event_details.remote_id)",
        [],
    )?;
    Ok(())
}

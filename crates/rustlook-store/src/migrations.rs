use rusqlite::Connection;

use crate::error::{Result, StoreError};

/// One script per schema version, applied in order. Never edit a script that shipped: add one.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_meta.sql"),
    include_str!("migrations/0002_mail.sql"),
    include_str!("migrations/0003_rich_body.sql"),
    include_str!("migrations/0004_photos.sql"),
    include_str!("migrations/0005_sender_internal.sql"),
    include_str!("migrations/0006_sender_checked.sql"),
    include_str!("migrations/0007_meetings.sql"),
    include_str!("migrations/0008_events.sql"),
];

/// The schema version this build writes.
pub fn latest_version() -> i64 {
    MIGRATIONS.len() as i64
}

/// Brings `connection` to the latest schema, one transaction per version.
pub(crate) fn migrate(connection: &mut Connection) -> Result<()> {
    migrate_to(connection, latest_version())
}

/// Stops at `target`, so tests can build a cache at an older version and upgrade it.
pub(crate) fn migrate_to(connection: &mut Connection, target: i64) -> Result<()> {
    let found: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if found > latest_version() {
        return Err(StoreError::SchemaTooNew {
            found,
            supported: latest_version(),
        });
    }
    let pending = MIGRATIONS
        .iter()
        .enumerate()
        .skip(found as usize)
        .take((target - found).max(0) as usize);
    for (index, script) in pending {
        let transaction = connection.transaction()?;
        transaction.execute_batch(script)?;
        transaction.pragma_update(None, "user_version", index as i64 + 1)?;
        transaction.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(connection: &Connection) -> i64 {
        connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn an_empty_database_reaches_the_latest_version() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        assert_eq!(version(&connection), latest_version());
    }

    #[test]
    fn migrating_twice_changes_nothing() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        connection
            .execute("INSERT INTO meta (key, value) VALUES ('k', 'v')", [])
            .unwrap();
        migrate(&mut connection).unwrap();
        let value: String = connection
            .query_row("SELECT value FROM meta WHERE key = 'k'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(value, "v");
    }

    #[test]
    fn every_previous_version_upgrades_to_the_latest() {
        for start in 0..latest_version() {
            let mut connection = Connection::open_in_memory().unwrap();
            migrate_to(&mut connection, start).unwrap();
            assert_eq!(version(&connection), start);
            migrate(&mut connection).unwrap();
            assert_eq!(
                version(&connection),
                latest_version(),
                "from version {start}"
            );
        }
    }

    #[test]
    fn a_cache_from_a_newer_build_is_refused_and_left_alone() {
        let mut connection = Connection::open_in_memory().unwrap();
        let newer = latest_version() + 1;
        connection
            .pragma_update(None, "user_version", newer)
            .unwrap();
        let error = migrate(&mut connection).unwrap_err();
        assert!(
            matches!(error, StoreError::SchemaTooNew { found, .. } if found == newer),
            "{error}"
        );
        assert_eq!(version(&connection), newer);
    }
}

//! Local actions on messages: instant in the UI, sent to the server in the background.
//!
//! An action changes the cache at once and goes into the outbox. [`MailEngine::flush_outbox`]
//! replays the outbox in order. When the server refuses an action, the cache is put back as
//! it was and the entry stays, marked failed, for the UI to explain. When the server cannot
//! be reached or the session expired, the action simply waits: nothing is lost.

use rustlook_store::{FolderKind, OutboxEntry};
use serde::{Deserialize, Serialize};

use crate::engine::{EngineError, EngineResult, MailEngine, now_millis};
use crate::source::{SourceError, SourceResult, WriteKind};

/// A message and the value the action replaced, to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Change<T> {
    id: i64,
    previous: T,
}

/// What the outbox stores for one action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Pending {
    SetRead {
        read: bool,
        messages: Vec<Change<bool>>,
    },
    SetFlagged {
        flagged: bool,
        messages: Vec<Change<bool>>,
    },
    Move {
        to_folder: i64,
        /// `previous` is the folder the message came from.
        messages: Vec<Change<i64>>,
    },
    /// Deleted for good. The rows are gone from the cache, so the server ids are kept here.
    Delete { remote_ids: Vec<String> },
}

impl Pending {
    fn kind(&self) -> &'static str {
        match self {
            Pending::SetRead { .. } => "set_read",
            Pending::SetFlagged { .. } => "set_flagged",
            Pending::Move { .. } => "move",
            Pending::Delete { .. } => "delete",
        }
    }
}

/// What a flush of the outbox did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlushReport {
    /// Actions the server accepted.
    pub sent: usize,
    /// Actions the server refused; the cache was put back.
    pub failed: usize,
    /// Actions still waiting (offline, session expired, or behind one that waits).
    pub waiting: i64,
}

/// The wait before an action that could not be sent is tried again.
fn retry_delay(attempts: i64) -> i64 {
    const BASE: i64 = 5_000;
    const CAP: i64 = 300_000;
    BASE.saturating_mul(1 << attempts.clamp(0, 10)).min(CAP)
}

impl MailEngine {
    /// The account all of `ids` belong to, with the messages found.
    fn messages_of_one_account(
        &self,
        ids: &[i64],
    ) -> EngineResult<Option<(i64, Vec<rustlook_store::Message>)>> {
        let mut messages = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(message) = self.store.message(*id)? {
                messages.push(message);
            }
        }
        let Some(account_id) = messages.first().map(|message| message.account_id) else {
            return Ok(None);
        };
        if messages
            .iter()
            .any(|message| message.account_id != account_id)
        {
            return Err(EngineError::MixedAccounts);
        }
        Ok(Some((account_id, messages)))
    }

    fn enqueue(&self, account_id: i64, pending: &Pending) -> EngineResult<()> {
        let payload = serde_json::to_string(pending).expect("pending actions serialize");
        self.store
            .enqueue_outbox(account_id, pending.kind(), &payload)?;
        Ok(())
    }

    /// Marks messages read or unread. Returns how many changed.
    pub fn mark_read(&self, ids: &[i64], read: bool) -> EngineResult<usize> {
        self.check_writable(WriteKind::Marks)?;
        let Some((account_id, messages)) = self.messages_of_one_account(ids)? else {
            return Ok(0);
        };
        let changes: Vec<Change<bool>> = messages
            .iter()
            .filter(|message| message.is_read != read)
            .map(|message| Change {
                id: message.id,
                previous: message.is_read,
            })
            .collect();
        if changes.is_empty() {
            return Ok(0);
        }
        let changed: Vec<i64> = changes.iter().map(|change| change.id).collect();
        self.store.set_read(&changed, read)?;
        self.enqueue(
            account_id,
            &Pending::SetRead {
                read,
                messages: changes,
            },
        )?;
        Ok(changed.len())
    }

    /// Sets or clears the follow-up flag. Returns how many changed.
    pub fn set_flagged(&self, ids: &[i64], flagged: bool) -> EngineResult<usize> {
        self.check_writable(WriteKind::Marks)?;
        let Some((account_id, messages)) = self.messages_of_one_account(ids)? else {
            return Ok(0);
        };
        let changes: Vec<Change<bool>> = messages
            .iter()
            .filter(|message| message.is_flagged != flagged)
            .map(|message| Change {
                id: message.id,
                previous: message.is_flagged,
            })
            .collect();
        if changes.is_empty() {
            return Ok(0);
        }
        let changed: Vec<i64> = changes.iter().map(|change| change.id).collect();
        self.store.set_flagged(&changed, flagged)?;
        self.enqueue(
            account_id,
            &Pending::SetFlagged {
                flagged,
                messages: changes,
            },
        )?;
        Ok(changed.len())
    }

    /// Moves messages to a folder. Returns how many moved.
    pub fn move_to(&self, ids: &[i64], to_folder_id: i64) -> EngineResult<usize> {
        self.check_writable(WriteKind::Moves)?;
        let Some((account_id, messages)) = self.messages_of_one_account(ids)? else {
            return Ok(0);
        };
        let folder = self
            .store
            .folder(to_folder_id)?
            .filter(|folder| folder.account_id == account_id)
            .ok_or(EngineError::UnknownFolder(to_folder_id))?;
        let changes: Vec<Change<i64>> = messages
            .iter()
            .filter(|message| message.folder_id != folder.id)
            .map(|message| Change {
                id: message.id,
                previous: message.folder_id,
            })
            .collect();
        if changes.is_empty() {
            return Ok(0);
        }
        let moved: Vec<i64> = changes.iter().map(|change| change.id).collect();
        self.store.move_messages(&moved, folder.id)?;
        self.enqueue(
            account_id,
            &Pending::Move {
                to_folder: folder.id,
                messages: changes,
            },
        )?;
        Ok(moved.len())
    }

    fn move_to_kind(
        &self,
        ids: &[i64],
        kind: FolderKind,
        name: &'static str,
    ) -> EngineResult<usize> {
        let Some((account_id, _)) = self.messages_of_one_account(ids)? else {
            return Ok(0);
        };
        let folder = self
            .store
            .folder_by_kind(account_id, kind)?
            .ok_or(EngineError::NoSuchFolder(name))?;
        self.move_to(ids, folder.id)
    }

    /// Moves messages to the archive.
    pub fn archive(&self, ids: &[i64]) -> EngineResult<usize> {
        self.move_to_kind(ids, FolderKind::Archive, "archive")
    }

    /// Deletes messages: to the deleted items, or for good when they are already there and
    /// the mailbox allows it.
    pub fn delete(&self, ids: &[i64]) -> EngineResult<usize> {
        self.check_writable(WriteKind::Moves)?;
        let Some((account_id, messages)) = self.messages_of_one_account(ids)? else {
            return Ok(0);
        };
        let deleted_folder = self
            .store
            .folder_by_kind(account_id, FolderKind::Deleted)?
            .ok_or(EngineError::NoSuchFolder("deleted items"))?;
        let (already_deleted, to_trash): (Vec<_>, Vec<_>) = messages
            .into_iter()
            .partition(|message| message.folder_id == deleted_folder.id);
        let mut count = 0;
        if !to_trash.is_empty() {
            let ids: Vec<i64> = to_trash.iter().map(|message| message.id).collect();
            count += self.move_to(&ids, deleted_folder.id)?;
        }
        // Where the server keeps what is deleted, deleting it again changes nothing.
        if !already_deleted.is_empty() && self.source.deletes_for_good() {
            let ids: Vec<i64> = already_deleted.iter().map(|message| message.id).collect();
            let remote_ids = already_deleted
                .into_iter()
                .map(|message| message.remote_id)
                .collect();
            count += self.store.delete_messages(&ids)?;
            self.enqueue(account_id, &Pending::Delete { remote_ids })?;
        }
        Ok(count)
    }

    /// The server ids of the messages of `changes` that are still in the cache.
    fn remote_ids<T>(&self, changes: &[Change<T>]) -> EngineResult<Vec<(i64, String)>> {
        let mut ids = Vec::with_capacity(changes.len());
        for change in changes {
            if let Some(message) = self.store.message(change.id)? {
                ids.push((message.id, message.remote_id));
            }
        }
        Ok(ids)
    }

    async fn replay(&self, pending: &Pending) -> EngineResult<SourceResult<()>> {
        let remote = |pairs: &[(i64, String)]| -> Vec<String> {
            pairs
                .iter()
                .map(|(_, remote_id)| remote_id.clone())
                .collect()
        };
        Ok(match pending {
            Pending::SetRead { read, messages } => {
                let ids = remote(&self.remote_ids(messages)?);
                if ids.is_empty() {
                    return Ok(Ok(()));
                }
                self.source.set_read(&ids, *read).await
            }
            Pending::SetFlagged { flagged, messages } => {
                let ids = remote(&self.remote_ids(messages)?);
                if ids.is_empty() {
                    return Ok(Ok(()));
                }
                self.source.set_flagged(&ids, *flagged).await
            }
            Pending::Move {
                to_folder,
                messages,
            } => {
                let pairs = self.remote_ids(messages)?;
                let Some(folder) = self.store.folder(*to_folder)? else {
                    return Ok(Err(SourceError::Refused(
                        "the folder no longer exists".into(),
                    )));
                };
                if pairs.is_empty() {
                    return Ok(Ok(()));
                }
                match self
                    .source
                    .move_messages(&remote(&pairs), &folder.remote_id)
                    .await
                {
                    Ok(new_ids) => {
                        for ((id, _), new_id) in pairs.iter().zip(new_ids) {
                            if let Some(new_id) = new_id {
                                self.store.set_remote_id(*id, &new_id)?;
                            }
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            Pending::Delete { remote_ids } => self.source.delete_messages(remote_ids).await,
        })
    }

    /// Puts the cache back as it was before a refused action.
    fn undo(&self, pending: &Pending) -> EngineResult<()> {
        match pending {
            Pending::SetRead { messages, .. } => {
                for change in messages {
                    self.store.set_read(&[change.id], change.previous)?;
                }
            }
            Pending::SetFlagged { messages, .. } => {
                for change in messages {
                    self.store.set_flagged(&[change.id], change.previous)?;
                }
            }
            Pending::Move { messages, .. } => {
                for change in messages {
                    self.store.move_messages(&[change.id], change.previous)?;
                }
            }
            // The rows are gone; the next sync brings the messages back.
            Pending::Delete { .. } => {}
        }
        Ok(())
    }

    /// Sends the queued actions of the account, oldest first.
    pub async fn flush_outbox(&self, account_id: i64) -> EngineResult<FlushReport> {
        self.flush_outbox_at(account_id, now_millis()).await
    }

    /// [`MailEngine::flush_outbox`] with the time given, for tests.
    pub async fn flush_outbox_at(&self, account_id: i64, now: i64) -> EngineResult<FlushReport> {
        let mut report = FlushReport::default();
        while let Some(entry) = self.store.next_outbox(account_id, now)? {
            let Ok(pending) = serde_json::from_str::<Pending>(&entry.payload) else {
                self.store
                    .fail_outbox(entry.id, "this action was written by another version")?;
                report.failed += 1;
                continue;
            };
            self.store.mark_outbox_in_flight(entry.id)?;
            match self.replay(&pending).await? {
                Ok(()) => {
                    self.store.remove_outbox(entry.id)?;
                    report.sent += 1;
                }
                Err(error) if error.is_transient() => {
                    // A sign-in is all an expired session needs: no point in backing off.
                    let wait = match error {
                        SourceError::SignInRequired => 0,
                        _ => retry_delay(entry.attempts),
                    };
                    self.store
                        .retry_outbox_later(entry.id, &error.to_string(), now + wait)?;
                    break;
                }
                Err(error) => {
                    self.undo(&pending)?;
                    self.store.fail_outbox(entry.id, &error.to_string())?;
                    report.failed += 1;
                }
            }
        }
        report.waiting = self.store.pending_outbox_count(account_id)?;
        Ok(report)
    }

    /// The actions the server refused, for the UI to show and dismiss.
    pub fn failed_actions(&self, account_id: i64) -> EngineResult<Vec<OutboxEntry>> {
        Ok(self
            .store
            .outbox(account_id)?
            .into_iter()
            .filter(|entry| entry.state == rustlook_store::OutboxState::Failed)
            .collect())
    }

    /// Forgets a refused action once the user has seen it.
    pub fn dismiss_failed_action(&self, entry_id: i64) -> EngineResult<()> {
        Ok(self.store.remove_outbox(entry_id)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_up_to_five_minutes() {
        assert_eq!(retry_delay(0), 5_000);
        assert_eq!(retry_delay(1), 10_000);
        assert_eq!(retry_delay(3), 40_000);
        assert_eq!(retry_delay(10), 300_000);
        assert_eq!(retry_delay(1_000), 300_000);
        assert_eq!(retry_delay(-1), 5_000);
    }

    #[test]
    fn the_outbox_payload_is_stable() {
        let pending = Pending::Move {
            to_folder: 3,
            messages: vec![Change { id: 7, previous: 1 }],
        };
        let json = serde_json::to_string(&pending).unwrap();
        assert_eq!(
            json,
            r#"{"action":"move","to_folder":3,"messages":[{"id":7,"previous":1}]}"#
        );
        assert_eq!(serde_json::from_str::<Pending>(&json).unwrap(), pending);
        assert_eq!(pending.kind(), "move");
    }
}

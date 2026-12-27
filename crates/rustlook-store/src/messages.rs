use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use crate::error::{Result, StoreError};
use crate::folders::adjust_counts;
use crate::models::{
    Attachment, Importance, Meeting, Message, MessageBody, MessageKind, NewAttachment, NewMessage,
    Recipient, UpsertStats,
};
use crate::store::{Store, now_millis};

const COLUMNS: &str = "id, account_id, folder_id, remote_id, conversation_id, sender_name, \
     sender_address, to_json, cc_json, bcc_json, subject, preview, received_at, sent_at, is_read, \
     is_flagged, is_draft, importance, categories_json, has_attachments, size, change_key, \
     body_html IS NOT NULL, sender_internal, kind";

/// The same columns for a query that names the table `m`.
pub(crate) const COLUMNS_QUALIFIED: &str = "m.id, m.account_id, m.folder_id, m.remote_id,      m.conversation_id, m.sender_name, m.sender_address, m.to_json, m.cc_json, m.bcc_json,      m.subject, m.preview, m.received_at, m.sent_at, m.is_read, m.is_flagged, m.is_draft,      m.importance, m.categories_json, m.has_attachments, m.size, m.change_key,      m.body_html IS NOT NULL, m.sender_internal, m.kind";

/// How many columns [`COLUMNS`] and [`COLUMNS_QUALIFIED`] select: what a query adds after
/// them starts at this index.
pub(crate) const MESSAGE_COLUMN_COUNT: usize = 25;

/// Newest first; messages without a date last.
const NEWEST_FIRST: &str = "ORDER BY received_at IS NULL, received_at DESC, id DESC";

fn json_list<T: serde::de::DeserializeOwned>(text: String) -> Vec<T> {
    serde_json::from_str(&text).unwrap_or_default()
}

fn to_json<T: serde::Serialize>(values: &[T]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned())
}

pub(crate) fn message_from(row: &Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: row.get(0)?,
        account_id: row.get(1)?,
        folder_id: row.get(2)?,
        remote_id: row.get(3)?,
        conversation_id: row.get(4)?,
        sender: Recipient {
            name: row.get(5)?,
            address: row.get(6)?,
        },
        to: json_list(row.get(7)?),
        cc: json_list(row.get(8)?),
        bcc: json_list(row.get(9)?),
        subject: row.get(10)?,
        preview: row.get(11)?,
        received_at: row.get(12)?,
        sent_at: row.get(13)?,
        is_read: row.get(14)?,
        is_flagged: row.get(15)?,
        is_draft: row.get(16)?,
        importance: Importance::parse(&row.get::<_, String>(17)?),
        categories: json_list(row.get(18)?),
        has_attachments: row.get(19)?,
        size: row.get(20)?,
        change_key: row.get(21)?,
        has_body: row.get(22)?,
        sender_internal: row.get(23)?,
        kind: row
            .get::<_, Option<String>>(MESSAGE_COLUMN_COUNT - 1)?
            .map(|kind| MessageKind::parse(&kind)),
    })
}

fn people(recipients: &[Recipient]) -> String {
    recipients
        .iter()
        .flat_map(|recipient| [recipient.name.as_str(), recipient.address.as_str()])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Writes the search row of message `id` from what the cache holds now.
fn index_message(connection: &Connection, id: i64) -> Result<()> {
    connection.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
    let row = connection
        .query_row(
            "SELECT subject, sender_name, sender_address, to_json, cc_json, bcc_json,
                    coalesce(body_text, preview)
             FROM messages WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((subject, sender_name, sender_address, to, cc, bcc, body)) = row else {
        return Ok(());
    };
    let mut recipients: Vec<Recipient> = json_list(to);
    recipients.extend(json_list::<Recipient>(cc));
    recipients.extend(json_list::<Recipient>(bcc));
    connection.execute(
        "INSERT INTO messages_fts (rowid, subject, sender, recipients, body)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            subject,
            format!("{sender_name} {sender_address}"),
            people(&recipients),
            body
        ],
    )?;
    Ok(())
}

/// `?,?,?` for `count` values.
fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

/// Folder and read state of the given messages.
fn placements(connection: &Connection, ids: &[i64]) -> Result<Vec<(i64, i64, bool)>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = connection.prepare(&format!(
        "SELECT id, folder_id, is_read FROM messages WHERE id IN ({})",
        placeholders(ids.len())
    ))?;
    let rows = statement
        .query_map(params_from_iter(ids), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

impl Store {
    /// Adds or updates message headers in a folder, in one transaction. A message that is
    /// already cached under another folder moves here. Bodies stay, except for a draft whose
    /// change key moved: its body was edited.
    pub fn upsert_messages(&self, folder_id: i64, messages: &[NewMessage]) -> Result<UpsertStats> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let account_id: i64 = transaction
            .query_row(
                "SELECT account_id FROM folders WHERE id = ?1",
                [folder_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::UnknownFolder(folder_id))?;
        let mut stats = UpsertStats::default();
        {
            let mut find = transaction.prepare(
                "SELECT id, change_key, is_draft FROM messages
                 WHERE account_id = ?1 AND remote_id = ?2",
            )?;
            let mut insert = transaction.prepare(
                "INSERT INTO messages (account_id, folder_id, remote_id, conversation_id,
                     sender_name, sender_address, to_json, cc_json, bcc_json, subject, preview,
                     received_at, sent_at, is_read, is_flagged, is_draft, importance,
                     categories_json, has_attachments, size, change_key, sender_internal, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                         ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
            )?;
            let mut update = transaction.prepare(
                // The list only knows display names; once a message was opened, its full
                // recipients are kept.
                "UPDATE messages SET folder_id = ?2, conversation_id = ?4, sender_name = ?5,
                     sender_address = ?6,
                     to_json = CASE WHEN body_fetched_at IS NULL THEN ?7 ELSE to_json END,
                     cc_json = CASE WHEN body_fetched_at IS NULL THEN ?8 ELSE cc_json END,
                     bcc_json = CASE WHEN body_fetched_at IS NULL THEN ?9 ELSE bcc_json END,
                     subject = ?10, preview = ?11, received_at = ?12, sent_at = ?13,
                     is_read = ?14, is_flagged = ?15, is_draft = ?16, importance = ?17,
                     categories_json = ?18, has_attachments = ?19, size = ?20, change_key = ?21,
                     sender_internal = CASE WHEN sender_checked_at IS NULL THEN ?22
                                            ELSE sender_internal END,
                     kind = coalesce(?23, kind)
                 WHERE account_id = ?1 AND remote_id = ?3",
            )?;
            for message in messages {
                let existing: Option<(i64, Option<String>, bool)> = find
                    .query_row(params![account_id, message.remote_id], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .optional()?;
                let values = params![
                    account_id,
                    folder_id,
                    message.remote_id,
                    message.conversation_id,
                    message.sender.name,
                    message.sender.address,
                    to_json(&message.to),
                    to_json(&message.cc),
                    to_json(&message.bcc),
                    message.subject,
                    message.preview,
                    message.received_at,
                    message.sent_at,
                    message.is_read,
                    message.is_flagged,
                    message.is_draft,
                    message.importance.as_str(),
                    to_json(&message.categories),
                    message.has_attachments,
                    message.size,
                    message.change_key,
                    message.sender_internal,
                    message.kind.map(MessageKind::as_str),
                ];
                let id = match existing {
                    Some((id, old_key, was_draft)) => {
                        update.execute(values)?;
                        if was_draft && old_key != message.change_key {
                            transaction.execute(
                                "UPDATE messages SET body_html = NULL, body_text = NULL,
                                     body_rich = NULL, body_fetched_at = NULL WHERE id = ?1",
                                [id],
                            )?;
                        }
                        stats.updated += 1;
                        id
                    }
                    None => {
                        insert.execute(values)?;
                        stats.inserted += 1;
                        transaction.last_insert_rowid()
                    }
                };
                index_message(&transaction, id)?;
            }
        }
        transaction.commit()?;
        Ok(stats)
    }

    /// A page of the folder, newest first.
    pub fn messages_in_folder(
        &self,
        folder_id: i64,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Message>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM messages WHERE folder_id = ?1 {NEWEST_FIRST} LIMIT ?2 OFFSET ?3"
        ))?;
        let messages = statement
            .query_map(
                params![folder_id, limit as i64, offset as i64],
                message_from,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(messages)
    }

    /// When the newest cached message of the folder was received.
    pub fn newest_received(&self, folder_id: i64) -> Result<Option<i64>> {
        Ok(self.lock()?.query_row(
            "SELECT max(received_at) FROM messages WHERE folder_id = ?1",
            [folder_id],
            |row| row.get(0),
        )?)
    }

    pub fn count_messages(&self, folder_id: i64) -> Result<i64> {
        Ok(self.lock()?.query_row(
            "SELECT count(*) FROM messages WHERE folder_id = ?1",
            [folder_id],
            |row| row.get(0),
        )?)
    }

    pub fn message(&self, id: i64) -> Result<Option<Message>> {
        Ok(self
            .lock()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM messages WHERE id = ?1"),
                [id],
                message_from,
            )
            .optional()?)
    }

    pub fn message_by_remote_id(
        &self,
        account_id: i64,
        remote_id: &str,
    ) -> Result<Option<Message>> {
        Ok(self
            .lock()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM messages WHERE account_id = ?1 AND remote_id = ?2"),
                params![account_id, remote_id],
                message_from,
            )
            .optional()?)
    }

    /// The messages of a conversation across folders, oldest first.
    pub fn conversation(&self, account_id: i64, conversation_id: &str) -> Result<Vec<Message>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM messages WHERE account_id = ?1 AND conversation_id = ?2
             ORDER BY coalesce(received_at, sent_at), id"
        ))?;
        let messages = statement
            .query_map(params![account_id, conversation_id], message_from)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(messages)
    }

    /// The server id and change key of every cached message of the folder, for the sync to
    /// compare with what the server lists.
    pub fn remote_keys(&self, folder_id: i64) -> Result<Vec<(String, Option<String>)>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare_cached("SELECT remote_id, change_key FROM messages WHERE folder_id = ?1")?;
        let keys = statement
            .query_map([folder_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(keys)
    }

    /// Records what the message itself says of its sender: a colleague or not. A sync of
    /// the list does not change it afterwards.
    pub fn set_sender_internal(&self, id: i64, internal: bool) -> Result<()> {
        self.lock()?.execute(
            "UPDATE messages SET sender_internal = ?2, sender_checked_at = ?3 WHERE id = ?1",
            params![id, internal, now_millis()],
        )?;
        Ok(())
    }

    /// Records what a message is to a calendar, as the message itself says.
    pub fn set_kind(&self, id: i64, kind: MessageKind) -> Result<()> {
        self.lock()?.execute(
            "UPDATE messages SET kind = ?2 WHERE id = ?1",
            params![id, kind.as_str()],
        )?;
        Ok(())
    }

    /// Keeps the meeting a message is about.
    pub fn set_meeting(&self, id: i64, meeting: &Meeting) -> Result<()> {
        let json = serde_json::to_string(meeting).unwrap_or_default();
        self.lock()?.execute(
            "UPDATE messages SET meeting_json = ?2 WHERE id = ?1",
            params![id, json],
        )?;
        Ok(())
    }

    /// The meeting a message is about, as it was the last time it was asked for.
    pub fn meeting(&self, id: i64) -> Result<Option<Meeting>> {
        let json: Option<String> = self
            .lock()?
            .query_row(
                "SELECT meeting_json FROM messages WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        // One an older or newer build wrote otherwise is asked for again.
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// The server ids of the cached messages of the folder received at or after `since`.
    /// Without `since`, all of them, including the messages that have no date.
    pub fn remote_ids_since(&self, folder_id: i64, since: Option<i64>) -> Result<Vec<String>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(
            "SELECT remote_id FROM messages
             WHERE folder_id = ?1 AND (?2 IS NULL OR received_at >= ?2)",
        )?;
        let ids = statement
            .query_map(params![folder_id, since], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Records the new server id of a message, which a move on the server may change.
    pub fn set_remote_id(&self, id: i64, remote_id: &str) -> Result<()> {
        self.lock()?.execute(
            "UPDATE messages SET remote_id = ?2 WHERE id = ?1",
            params![id, remote_id],
        )?;
        Ok(())
    }

    /// Stores the body of a message and indexes its text for the search.
    pub fn set_body(&self, id: i64, html: &str, text: &str) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "UPDATE messages SET body_html = ?2, body_text = ?3, body_rich = NULL,
                 body_fetched_at = ?4
             WHERE id = ?1",
            params![id, html, text, now_millis()],
        )?;
        index_message(&transaction, id)?;
        transaction.commit()?;
        Ok(())
    }

    /// Stores the body as its sender styled it, beside the plain one [`Store::set_body`]
    /// stored. Does nothing for a message without body.
    pub fn set_rich_body(&self, id: i64, rich: &str) -> Result<()> {
        self.lock()?.execute(
            "UPDATE messages SET body_rich = ?2 WHERE id = ?1 AND body_html IS NOT NULL",
            params![id, rich],
        )?;
        Ok(())
    }

    /// Records the full recipients of a message, known once it was opened.
    pub fn set_recipients(
        &self,
        id: i64,
        to: &[Recipient],
        cc: &[Recipient],
        bcc: &[Recipient],
    ) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "UPDATE messages SET to_json = ?2, cc_json = ?3, bcc_json = ?4 WHERE id = ?1",
            params![id, to_json(to), to_json(cc), to_json(bcc)],
        )?;
        index_message(&transaction, id)?;
        transaction.commit()?;
        Ok(())
    }

    /// The cached body, `None` until it was fetched.
    pub fn body(&self, id: i64) -> Result<Option<MessageBody>> {
        let body = self
            .lock()?
            .query_row(
                "SELECT body_html, coalesce(body_text, ''), coalesce(body_fetched_at, 0),
                        body_rich, sender_checked_at IS NOT NULL, kind IS NOT NULL
                 FROM messages WHERE id = ?1 AND body_html IS NOT NULL",
                [id],
                |row| {
                    Ok(MessageBody {
                        html: row.get(0)?,
                        text: row.get(1)?,
                        fetched_at: row.get(2)?,
                        rich: row.get(3)?,
                        sender_checked: row.get(4)?,
                        kind_known: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(body)
    }

    /// Marks messages read or unread and keeps the unread counters of their folders in step.
    /// Returns how many messages changed.
    pub fn set_read(&self, ids: &[i64], read: bool) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let mut changed = 0;
        for (id, folder_id, was_read) in placements(&transaction, ids)? {
            if was_read == read {
                continue;
            }
            transaction.execute(
                "UPDATE messages SET is_read = ?2 WHERE id = ?1",
                params![id, read],
            )?;
            adjust_counts(&transaction, folder_id, 0, if read { -1 } else { 1 })?;
            changed += 1;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Sets or clears the follow-up flag. Returns how many messages changed.
    pub fn set_flagged(&self, ids: &[i64], flagged: bool) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut values: Vec<rusqlite::types::Value> = vec![flagged.into()];
        values.extend(ids.iter().map(|id| rusqlite::types::Value::from(*id)));
        Ok(self.lock()?.execute(
            &format!(
                "UPDATE messages SET is_flagged = ?1 WHERE is_flagged != ?1 AND id IN ({})",
                placeholders(ids.len())
            ),
            params_from_iter(values),
        )?)
    }

    /// Moves messages to another folder of the same account and keeps the counters of both
    /// folders in step. Returns how many messages moved.
    pub fn move_messages(&self, ids: &[i64], to_folder_id: i64) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let mut moved = 0;
        for (id, folder_id, was_read) in placements(&transaction, ids)? {
            if folder_id == to_folder_id {
                continue;
            }
            transaction.execute(
                "UPDATE messages SET folder_id = ?2 WHERE id = ?1",
                params![id, to_folder_id],
            )?;
            let unread = i64::from(!was_read);
            adjust_counts(&transaction, folder_id, -1, -unread)?;
            adjust_counts(&transaction, to_folder_id, 1, unread)?;
            moved += 1;
        }
        transaction.commit()?;
        Ok(moved)
    }

    /// Removes messages from the cache and keeps the folder counters in step.
    pub fn delete_messages(&self, ids: &[i64]) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let mut deleted = 0;
        for (id, folder_id, was_read) in placements(&transaction, ids)? {
            transaction.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
            transaction.execute("DELETE FROM messages WHERE id = ?1", [id])?;
            adjust_counts(&transaction, folder_id, -1, -i64::from(!was_read))?;
            deleted += 1;
        }
        transaction.commit()?;
        Ok(deleted)
    }

    /// Removes messages the server no longer has. The folder counters are left alone: the
    /// sync sets them from the server.
    pub fn forget_remote_ids(&self, account_id: i64, remote_ids: &[String]) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let mut forgotten = 0;
        for remote_id in remote_ids {
            let id: Option<i64> = transaction
                .query_row(
                    "SELECT id FROM messages WHERE account_id = ?1 AND remote_id = ?2",
                    params![account_id, remote_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = id {
                transaction.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
                transaction.execute("DELETE FROM messages WHERE id = ?1", [id])?;
                forgotten += 1;
            }
        }
        transaction.commit()?;
        Ok(forgotten)
    }

    /// Drops the cached bodies of messages received before `cutoff`, keeping their headers.
    /// The search then only knows their subject, people and preview. Drafts keep their body.
    pub fn purge_bodies_before(&self, cutoff: i64) -> Result<usize> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let ids: Vec<i64> = transaction
            .prepare(
                "SELECT id FROM messages
                 WHERE body_html IS NOT NULL AND is_draft = 0 AND received_at < ?1",
            )?
            .query_map([cutoff], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in &ids {
            transaction.execute(
                "UPDATE messages SET body_html = NULL, body_text = NULL, body_rich = NULL,
                     body_fetched_at = NULL
                 WHERE id = ?1",
                [id],
            )?;
            index_message(&transaction, *id)?;
        }
        transaction.commit()?;
        Ok(ids.len())
    }

    /// Makes the cached attachments of a message match `attachments`. The local path of a
    /// file that was already downloaded stays.
    pub fn replace_attachments(
        &self,
        message_id: i64,
        attachments: &[NewAttachment],
    ) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        for attachment in attachments {
            transaction.execute(
                "INSERT INTO attachments (message_id, remote_id, name, mime_type, size, is_inline,
                                          content_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (message_id, remote_id) DO UPDATE SET
                     name = excluded.name, mime_type = excluded.mime_type, size = excluded.size,
                     is_inline = excluded.is_inline, content_id = excluded.content_id",
                params![
                    message_id,
                    attachment.remote_id,
                    attachment.name,
                    attachment.mime_type,
                    attachment.size,
                    attachment.is_inline,
                    attachment.content_id,
                ],
            )?;
        }
        let cached: Vec<(i64, String)> = transaction
            .prepare("SELECT id, remote_id FROM attachments WHERE message_id = ?1")?
            .query_map([message_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, remote_id) in cached {
            if !attachments.iter().any(|kept| kept.remote_id == remote_id) {
                transaction.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn attachments(&self, message_id: i64) -> Result<Vec<Attachment>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(
            "SELECT id, message_id, remote_id, name, mime_type, size, is_inline, content_id,
                    local_path
             FROM attachments WHERE message_id = ?1 ORDER BY id",
        )?;
        let attachments = statement
            .query_map([message_id], |row| {
                Ok(Attachment {
                    id: row.get(0)?,
                    message_id: row.get(1)?,
                    remote_id: row.get(2)?,
                    name: row.get(3)?,
                    mime_type: row.get(4)?,
                    size: row.get(5)?,
                    is_inline: row.get(6)?,
                    content_id: row.get(7)?,
                    local_path: row.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(attachments)
    }

    pub fn attachment(&self, id: i64) -> Result<Option<Attachment>> {
        let connection = self.lock()?;
        Ok(connection
            .query_row(
                "SELECT id, message_id, remote_id, name, mime_type, size, is_inline, content_id,
                        local_path
                 FROM attachments WHERE id = ?1",
                [id],
                |row| {
                    Ok(Attachment {
                        id: row.get(0)?,
                        message_id: row.get(1)?,
                        remote_id: row.get(2)?,
                        name: row.get(3)?,
                        mime_type: row.get(4)?,
                        size: row.get(5)?,
                        is_inline: row.get(6)?,
                        content_id: row.get(7)?,
                        local_path: row.get(8)?,
                    })
                },
            )
            .optional()?)
    }

    /// Records where a downloaded attachment is cached, or that it no longer is.
    pub fn set_attachment_path(&self, attachment_id: i64, local_path: Option<&str>) -> Result<()> {
        self.lock()?.execute(
            "UPDATE attachments SET local_path = ?2 WHERE id = ?1",
            params![attachment_id, local_path],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_count_matches_both_lists() {
        assert_eq!(COLUMNS.split(',').count(), MESSAGE_COLUMN_COUNT);
        assert_eq!(COLUMNS_QUALIFIED.split(',').count(), MESSAGE_COLUMN_COUNT);
    }
}

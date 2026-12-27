//! Drafts and sending: the engine side of writing mail.
//!
//! A draft lives on the server, in the Drafts folder, like in Outlook: it is saved there
//! while it is written, and sending it is one more call. The cache mirrors it at once. The
//! Markdown the user typed is kept beside it in the cache, so that a draft opened again is
//! edited as it was written, not as the HTML it became.

use rustlook_store::{FolderKind, MessageKind, NewMessage, Recipient};

use crate::compose::{ComposeKind, Draft, Problem};
use crate::engine::{EngineError, EngineResult, MailEngine, now_millis};
use crate::html::{Document, sanitize};
use crate::source::WriteKind;

/// Where the Markdown of a draft is kept in the cache.
fn source_key(account_id: i64, remote_id: &str) -> String {
    format!("draft-source:{account_id}:{remote_id}")
}

impl MailEngine {
    /// Saves the draft on the server and mirrors it in the cache. Returns its id in the
    /// cache. The draft learns the id the server gave it, so the next save updates it.
    pub async fn save_draft(&self, account_id: i64, draft: &mut Draft) -> EngineResult<i64> {
        self.check_writable(WriteKind::Drafts)?;
        let folder = self
            .store
            .folder_by_kind(account_id, FolderKind::Drafts)?
            .ok_or(EngineError::NoSuchFolder("drafts"))?;
        let account = self
            .store
            .account(account_id)?
            .ok_or(EngineError::UnknownAccount(account_id))?;
        let outgoing = draft.outgoing(now_millis());
        let saved = self.source.save_draft(&outgoing).await?;
        if draft.remote_id.as_deref() != Some(saved.remote_id.as_str()) {
            draft.carried = saved.carried;
            draft.files_left_out = draft.kind == ComposeKind::Forward
                && !saved.threaded
                && self.has_files(account_id, draft.reference.as_deref())?;
            if let Some(old) = draft.remote_id.take() {
                // The server made a new draft: the old one is gone.
                self.store
                    .forget_remote_ids(account_id, std::slice::from_ref(&old))?;
                self.store.remove_meta(&source_key(account_id, &old))?;
            }
        }
        draft.remote_id = Some(saved.remote_id.clone());
        draft.change_key = saved.change_key.clone();

        self.store.upsert_messages(
            folder.id,
            &[NewMessage {
                remote_id: saved.remote_id.clone(),
                sender: Recipient::new(account.display_name, account.address),
                to: outgoing.to,
                cc: outgoing.cc,
                bcc: outgoing.bcc,
                subject: outgoing.subject,
                preview: outgoing.preview,
                received_at: Some(outgoing.composed_at),
                is_read: true,
                is_draft: true,
                has_attachments: !outgoing.attachments.is_empty() || !draft.carried.is_empty(),
                size: outgoing.html.len() as i64,
                change_key: saved.change_key,
                kind: Some(MessageKind::Message),
                ..NewMessage::default()
            }],
        )?;
        let message = self
            .store
            .message_by_remote_id(account_id, &saved.remote_id)?
            .ok_or_else(|| EngineError::UnknownDraft(saved.remote_id.clone()))?;
        let html = sanitize(&outgoing.html);
        let text = Document::from_sanitized_html(&html).to_text();
        self.store.set_body(message.id, &html, &text)?;
        if let Ok(source) = serde_json::to_string(draft) {
            self.store
                .set_meta(&source_key(account_id, &saved.remote_id), &source)?;
        }
        Ok(message.id)
    }

    /// Whether the message with this server id has files, as far as the cache knows.
    fn has_files(&self, account_id: i64, remote_id: Option<&str>) -> EngineResult<bool> {
        let Some(remote_id) = remote_id else {
            return Ok(false);
        };
        let message = self.store.message_by_remote_id(account_id, remote_id)?;
        Ok(message.is_some_and(|message| message.has_attachments))
    }

    /// Sends the draft: saves what is written, then asks the server to send it. Refuses a
    /// message that cannot be sent (no recipient, a wrong address, files too large) before
    /// anything goes to the server. Stops once, with [`EngineError::FilesLeftOut`], when the
    /// save finds that a forward goes without the files of its original: the caller tells the
    /// user, and calling again sends it.
    ///
    /// This is the only way mail leaves Rustlook. The caller asks the user first, unless they
    /// allowed AI agents to send in the settings.
    pub async fn send_draft(&self, account_id: i64, draft: &mut Draft) -> EngineResult<()> {
        self.check_writable(WriteKind::Send)?;
        if !draft.attachments.is_empty() {
            self.check_writable(WriteKind::Attachments)?;
        }
        let blocking: Vec<Problem> = draft
            .problems()
            .into_iter()
            .filter(Problem::is_blocking)
            .collect();
        if !blocking.is_empty() {
            return Err(EngineError::NotSendable(blocking));
        }
        let told = draft.files_left_out;
        self.save_draft(account_id, draft).await?;
        if draft.files_left_out && !told {
            return Err(EngineError::FilesLeftOut);
        }
        let remote_id = draft
            .remote_id
            .clone()
            .ok_or_else(|| EngineError::UnknownDraft(String::new()))?;
        // The draft now names its copy on the server, in the version just saved.
        self.source
            .send_draft(&draft.outgoing(now_millis()))
            .await?;
        self.remember_sent(&remote_id);
        // It left the Drafts folder; the next sync shows it in the sent items.
        self.store
            .forget_remote_ids(account_id, std::slice::from_ref(&remote_id))?;
        self.store
            .remove_meta(&source_key(account_id, &remote_id))?;
        Ok(())
    }

    /// Throws the draft away, on the server too when it was saved there.
    pub async fn discard_draft(&self, account_id: i64, draft: &Draft) -> EngineResult<()> {
        let Some(remote_id) = &draft.remote_id else {
            return Ok(());
        };
        self.check_writable(WriteKind::Drafts)?;
        self.source.discard_draft(remote_id).await?;
        self.store
            .forget_remote_ids(account_id, std::slice::from_ref(remote_id))?;
        self.store.remove_meta(&source_key(account_id, remote_id))?;
        Ok(())
    }

    /// Opens a message of the Drafts folder for editing. A draft Rustlook wrote comes back
    /// as it was typed; one written elsewhere comes back as the text of its body.
    pub async fn open_draft(&self, message_id: i64) -> EngineResult<Draft> {
        let message = self
            .store
            .message(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))?;
        if !message.is_draft {
            return Err(EngineError::NotADraft(message_id));
        }
        let kept = self
            .store
            .meta(&source_key(message.account_id, &message.remote_id))?
            .and_then(|source| serde_json::from_str::<Draft>(&source).ok())
            // Edited elsewhere since: what the server has wins.
            .filter(|draft| draft.change_key == message.change_key);
        if let Some(mut draft) = kept {
            draft.remote_id = Some(message.remote_id);
            return Ok(draft);
        }
        let body = self.body(message_id).await?;
        // The body is fetched with the full recipients.
        let message = self
            .store
            .message(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))?;
        let with_address = |people: Vec<Recipient>| {
            people
                .into_iter()
                .filter(|p| !p.address.is_empty())
                .collect()
        };
        Ok(Draft {
            remote_id: Some(message.remote_id),
            change_key: message.change_key,
            to: with_address(message.to),
            cc: with_address(message.cc),
            bcc: with_address(message.bcc),
            subject: message.subject,
            body: body.text.trim().to_owned(),
            ..Draft::default()
        })
    }

    /// People to complete a recipient field with: those of the cache first, at once and
    /// offline, then those of the directory when the server answers.
    pub async fn find_people(
        &self,
        account_id: i64,
        text: &str,
        limit: usize,
    ) -> EngineResult<Vec<Recipient>> {
        let mut people = self.store.people(account_id, text, limit)?;
        if people.len() < limit
            && !text.trim().is_empty()
            && let Ok(found) = self.source.find_people(text, limit).await
        {
            for person in found {
                let known = people
                    .iter()
                    .any(|other| other.address.eq_ignore_ascii_case(&person.address));
                if !known && people.len() < limit {
                    people.push(person);
                }
            }
        }
        Ok(people)
    }
}

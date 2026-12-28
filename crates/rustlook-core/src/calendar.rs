//! The calendar of the mailbox, read only: what an agenda shows, and one event in full.
//!
//! It is read apart from the mail: a calendar that cannot be read never holds the mail back.
//! Answering an invitation is in [`crate::meetings`].

use rustlook_store::{CachedEvents, EventDetails};

use crate::engine::{EngineResult, MailEngine, now_millis};
use crate::html::{Document, sanitize};
use crate::meetings::{join_link, join_page};
use crate::source::BodyContent;

impl MailEngine {
    /// What the cache knows of the calendar from `from` to `to`, in Unix milliseconds. Answers
    /// at once.
    pub fn cached_events(&self, account_id: i64, from: i64, to: i64) -> EngineResult<CachedEvents> {
        Ok(self.store.events(account_id, from, to)?)
    }

    /// Reads the calendar from `from` to `to` on the server, and keeps it. When the server
    /// cannot tell, the cache stays as it is.
    pub async fn events(&self, account_id: i64, from: i64, to: i64) -> EngineResult<CachedEvents> {
        let mut events = self.source.events(from, to).await?;
        // An event that only touches the range is not in it: it would be left behind when the
        // range is read again.
        events.retain(|event| event.start < to && (event.end > from || event.start >= from));
        for event in &mut events {
            // It comes from whoever wrote the invitation: only a page of a known service is
            // offered as the way into the meeting.
            event.join_url = event.join_url.as_deref().and_then(join_page);
        }
        self.store
            .replace_events(account_id, (from, to), &events, now_millis())?;
        self.cached_events(account_id, from, to)
    }

    /// Who attends an event and what it is about, as the cache has it. Answers at once.
    pub fn cached_event_details(
        &self,
        account_id: i64,
        remote_id: &str,
    ) -> EngineResult<Option<EventDetails>> {
        Ok(self.store.event_details(account_id, remote_id)?)
    }

    /// Who attends an event and what it is about, asked from the server each time: people
    /// answer meanwhile. Offline, what the cache has.
    pub async fn event_details(
        &self,
        account_id: i64,
        remote_id: &str,
    ) -> EngineResult<EventDetails> {
        let fetched = match self.source.event(remote_id).await {
            Ok(fetched) => fetched,
            Err(error) => {
                return match self.store.event_details(account_id, remote_id)? {
                    Some(cached) => Ok(cached),
                    None => Err(error.into()),
                };
            }
        };
        let (document, linked) = match &fetched.notes {
            BodyContent::Html(html) => (
                Document::from_sanitized_html(&sanitize(html)),
                join_link(html),
            ),
            BodyContent::Text(text) => (Document::from_plain_text(text), join_link(text)),
        };
        let details = EventDetails {
            attendees: fetched.attendees,
            notes: document.to_text().trim().to_owned(),
            location: fetched.location,
            organizer: fetched.organizer,
            join_url: fetched.join_url.as_deref().and_then(join_page).or(linked),
        };
        self.store
            .set_event_details(account_id, remote_id, &details)?;
        Ok(details)
    }
}

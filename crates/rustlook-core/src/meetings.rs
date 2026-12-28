//! Meetings that come by mail: reading what an invitation is about, and answering it.
//!
//! An answer is not one of the queued actions of [`crate::actions`]: mail leaves with it, so
//! it goes out while the user looks, or fails and says so. It is never sent again by itself.

use rustlook_store::{Meeting, MessageKind, Standing};

use crate::engine::{EngineError, EngineResult, MailEngine};
use crate::source::WriteKind;

/// The answer to an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeetingAnswer {
    Accept,
    Tentative,
    /// Not attending, but kept posted.
    Follow,
    Decline,
}

impl MeetingAnswer {
    /// Where the owner of the mailbox stands once they gave it.
    pub fn standing(self) -> Standing {
        match self {
            MeetingAnswer::Accept => Standing::Accepted,
            MeetingAnswer::Tentative => Standing::Tentative,
            MeetingAnswer::Follow => Standing::Followed,
            MeetingAnswer::Decline => Standing::Declined,
        }
    }

    /// Whether another time can go with it: neither with accepting the one there is, nor
    /// with a meeting one does not attend.
    pub fn may_propose(self) -> bool {
        matches!(self, MeetingAnswer::Tentative | MeetingAnswer::Decline)
    }
}

/// An answer to an invitation, with what goes along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingReply {
    pub answer: MeetingAnswer,
    /// A few words for the organizer, as typed.
    pub comment: String,
    /// Whether the organizer is told. Otherwise only the calendar changes.
    pub notify: bool,
    /// Another time to propose: start and end, in Unix milliseconds.
    pub proposed: Option<(i64, i64)>,
}

impl MeetingReply {
    /// The answer alone, which the organizer is told.
    pub fn new(answer: MeetingAnswer) -> Self {
        MeetingReply {
            answer,
            comment: String::new(),
            notify: true,
            proposed: None,
        }
    }

    /// Whether what goes along makes sense: a proposal ends after it starts, and needs
    /// somebody to be told and an answer that allows it.
    pub fn is_valid(&self) -> bool {
        self.proposed
            .is_none_or(|(start, end)| start < end && self.notify && self.answer.may_propose())
    }
}

impl MailEngine {
    /// The meeting a message is about, as the cache has it. Answers at once.
    pub fn cached_meeting(&self, message_id: i64) -> EngineResult<Option<Meeting>> {
        Ok(self.store.meeting(message_id)?)
    }

    /// The meeting a message is about, asked from the server each time: it may have been
    /// answered elsewhere, and the calendar around it changes. Offline, what the cache has.
    /// `None` for a message that is not about a meeting.
    pub async fn meeting(&self, message_id: i64) -> EngineResult<Option<Meeting>> {
        let message = self
            .store
            .message(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))?;
        if !message.kind.is_some_and(MessageKind::is_meeting) {
            return Ok(None);
        }
        let mut meeting = match self.source.meeting(&message.remote_id).await {
            Ok(meeting) => meeting,
            Err(error) => {
                return match self.store.meeting(message_id)? {
                    Some(cached) => Ok(Some(cached)),
                    None => Err(error.into()),
                };
            }
        };
        // Both come from whoever wrote the invitation: only a page of a known service is
        // offered as the way into the meeting.
        meeting.join_url = match meeting.join_url.as_deref().and_then(join_page) {
            Some(url) => Some(url),
            None => self
                .store
                .body(message_id)?
                .and_then(|body| join_link(body.rich.as_deref().unwrap_or(&body.html))),
        };
        self.store.set_meeting(message_id, &meeting)?;
        Ok(Some(meeting))
    }

    /// Answers an invitation. The caller had the user confirm it: unless the reply says not
    /// to notify, mail leaves with this.
    pub async fn answer_meeting(&self, message_id: i64, reply: &MeetingReply) -> EngineResult<()> {
        self.change_meeting(
            message_id,
            MessageKind::Invitation,
            async |remote_id| {
                if !reply.is_valid() {
                    return Err(EngineError::WrongProposal);
                }
                Ok(self.source.answer_meeting(remote_id, reply).await?)
            },
            |meeting| meeting.standing = reply.answer.standing(),
        )
        .await
    }

    /// Takes a meeting that was called off out of the calendar. Tells nobody.
    pub async fn remove_meeting(&self, message_id: i64) -> EngineResult<()> {
        self.change_meeting(
            message_id,
            MessageKind::Cancellation,
            async |remote_id| Ok(self.source.remove_meeting(remote_id).await?),
            |meeting| meeting.can_remove = false,
        )
        .await
    }

    async fn change_meeting(
        &self,
        message_id: i64,
        kind: MessageKind,
        change: impl AsyncFnOnce(&str) -> EngineResult<()>,
        remember: impl FnOnce(&mut Meeting),
    ) -> EngineResult<()> {
        self.check_writable(WriteKind::Meetings)?;
        let message = self
            .store
            .message(message_id)?
            .ok_or(EngineError::UnknownMessage(message_id))?;
        if message.kind != Some(kind) {
            return Err(EngineError::NotThatMeeting(message_id));
        }
        // The server may file the message away once it is answered: what was done to it
        // before must arrive first, while it still has the id the cache knows.
        self.flush_outbox(message.account_id).await?;
        change(&message.remote_id).await?;
        if let Some(mut meeting) = self.store.meeting(message_id)? {
            remember(&mut meeting);
            self.store.set_meeting(message_id, &meeting)?;
        }
        Ok(())
    }
}

/// The page to join a meeting on, out of the links of an invitation.
pub(crate) fn join_link(html: &str) -> Option<String> {
    html.match_indices("https://").find_map(|(start, _)| {
        let rest = &html[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .unwrap_or(rest.len());
        join_page(&rest[..end].replace("&amp;", "&"))
    })
}

/// `url` when it leads into a meeting of a service Rustlook knows, out of the wrapping
/// Outlook puts around links. The options and help pages of the same services do not count.
pub(crate) fn join_page(url: &str) -> Option<String> {
    let unwrapped = unwrap_safe_link(url);
    let url = unwrapped.as_deref().unwrap_or(url);
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    // `https://teams.microsoft.com@example.net/` is a page of example.net.
    let plain = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    let host = host.to_ascii_lowercase();
    let of = |domain: &str| {
        host.strip_suffix(domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    let joins = if of("teams.microsoft.com")
        || of("teams.live.com")
        || of("teams.cloud.microsoft")
        || of("teams.microsoft.us")
    {
        path.starts_with("/l/meetup-join/") || path.starts_with("/meet/")
    } else if of("zoom.us") {
        path.starts_with("/j/") || path.starts_with("/w/") || path.starts_with("/my/")
    } else if of("webex.com") {
        path.contains("/j.php") || path.starts_with("/meet/") || path.starts_with("/join/")
    } else {
        host == "meet.google.com" && path.len() > 1
    };
    let safe = !url.chars().any(|c| c.is_control() || c.is_whitespace());
    (plain && joins && safe).then(|| url.to_owned())
}

/// What a link of Safe Links leads to: `https://….safelinks.protection.outlook.com/?url=…`.
fn unwrap_safe_link(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let (page, query) = rest.split_once('?')?;
    let host = page.split('/').next()?.to_ascii_lowercase();
    if !host.ends_with(".safelinks.protection.outlook.com") {
        return None;
    }
    let target = query
        .split('&')
        .find_map(|parameter| parameter.strip_prefix("url="))?;
    percent_decoded(target)
}

fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_that_joins_is_told_from_the_others() {
        let body = r#"<a href="https://aka.ms/JoinTeamsMeeting?omkt=fr">Aide</a>
            <a href="https://teams.microsoft.com/meetingOptions/?organizerId=1">Options</a>
            <a href="https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?a=1&amp;b=2">Rejoindre</a>"#;
        assert_eq!(
            join_link(body).as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?a=1&b=2")
        );
        for url in [
            "https://teams.microsoft.com/meet/123?p=abc",
            "https://acme.zoom.us/j/123456",
            "https://meet.google.com/abc-defg-hij",
            "https://acme.webex.com/meet/ada",
        ] {
            assert_eq!(join_page(url).as_deref(), Some(url));
        }
        assert_eq!(join_link("<p>Salle Turing</p>"), None);
    }

    #[test]
    fn a_link_wrapped_by_outlook_is_unwrapped() {
        let wrapped = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fteams.microsoft.com%2Fl%2Fmeetup-join%2Fx&data=05";
        assert_eq!(
            join_page(wrapped).as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/x")
        );
        let elsewhere = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.net%2Fj%2F1&data=05";
        assert_eq!(join_page(elsewhere), None);
    }

    #[test]
    fn a_page_that_only_looks_like_a_meeting_is_not_offered() {
        for url in [
            "https://teams.microsoft.com@example.net/l/meetup-join/x",
            "https://teams.microsoft.com.example.net/l/meetup-join/x",
            "https://evilzoom.us/j/1",
            "http://acme.zoom.us/j/1",
            "javascript:alert(1)",
            "https://example.net/?url=https://acme.zoom.us/j/1",
        ] {
            assert_eq!(join_page(url), None, "{url}");
        }
    }

    #[test]
    fn a_proposal_has_a_beginning_an_end_and_somebody_to_tell() {
        let proposing = |answer, proposed, notify| {
            MeetingReply {
                proposed: Some(proposed),
                notify,
                ..MeetingReply::new(answer)
            }
            .is_valid()
        };
        assert!(MeetingReply::new(MeetingAnswer::Accept).is_valid());
        assert!(proposing(MeetingAnswer::Tentative, (1, 2), true));
        assert!(proposing(MeetingAnswer::Decline, (1, 2), true));
        assert!(!proposing(MeetingAnswer::Tentative, (2, 2), true));
        assert!(!proposing(MeetingAnswer::Tentative, (1, 2), false));
        assert!(!proposing(MeetingAnswer::Accept, (1, 2), true));
        assert!(!proposing(MeetingAnswer::Follow, (1, 2), true));
    }
}

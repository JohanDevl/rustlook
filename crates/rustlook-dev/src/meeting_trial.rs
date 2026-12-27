//! The part of `rustlook-dev write-check` that tries to answer invitations.
//!
//! Nobody can answer an invitation of their own: another account has to send these first,
//! with a subject that starts with [`SUBJECT`] and ends with what to try, one of the words
//! of [`TRIALS`]. For `remove`, that account sends such an invitation, then cancels it.
//! Every answer goes to that account, the only organizer the check ever writes to. Only
//! messages with these subjects are touched.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use rustlook_bridge::owa::meetings::{self, ItemKind, MeetingDetails, Standing};
use rustlook_bridge::{Bridge, BridgeError};
use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
use rustlook_core::source::MailSource;
use rustlook_core::store::{FolderKind, MessageKind, NewMessage};

/// What the subject of an invitation to try starts with.
const SUBJECT: &str = "Rustlook write check";
const COMMENT: &str = "This answer was written by `rustlook-dev write-check`.";
/// How far the time that is proposed is from the one of the invitation.
const LATER: i64 = 3_600_000;
const TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_secs(3);
/// How long something that must not show up gets to do so.
const QUIET: Duration = Duration::from_secs(15);

/// What to try, by the last word of the subject.
const TRIALS: [&str; 7] = [
    "accept",
    "tentative",
    "follow",
    "decline",
    "propose",
    "silent",
    "remove",
];

/// What the subject of a message asks to try. A cancellation has a word in front, in the
/// language of who sent it.
fn trial(subject: &str) -> Option<&'static str> {
    let (_, rest) = subject.split_once(SUBJECT)?;
    let word = rest.split_whitespace().last()?.to_lowercase();
    TRIALS.into_iter().find(|trial| *trial == word)
}

struct Folders {
    inbox: String,
    sent: String,
    drafts: String,
}

async fn newest(source: &dyn MailSource, folder: &str) -> anyhow::Result<Vec<NewMessage>> {
    Ok(source.messages(folder, 0, 50).await?.messages)
}

async fn ids(source: &dyn MailSource, folder: &str) -> anyhow::Result<HashSet<String>> {
    let messages = newest(source, folder).await?;
    Ok(messages.into_iter().map(|it| it.remote_id).collect())
}

/// Tries every invitation that is there, and says what had none.
pub async fn run(bridge: &dyn Bridge, source: &dyn MailSource) -> anyhow::Result<()> {
    let owner = source.mailbox().await.context("who owns the mailbox")?;
    let all = source.folders().await.context("folders")?;
    let folder = |kind: FolderKind| {
        all.iter()
            .find(|folder| folder.kind == kind)
            .map(|folder| folder.remote_id.clone())
            .with_context(|| format!("the mailbox has no {} folder", kind.as_str()))
    };
    let folders = Folders {
        inbox: folder(FolderKind::Inbox)?,
        sent: folder(FolderKind::Sent)?,
        drafts: folder(FolderKind::Drafts)?,
    };
    let mut tried: Vec<&str> = Vec::new();
    for message in newest(source, &folders.inbox).await? {
        let Some(word) = trial(&message.subject).filter(|word| !tried.contains(word)) else {
            continue;
        };
        let details = meetings::meeting(bridge, &message.remote_id)
            .await
            .with_context(|| format!("{word}: reading the meeting"))?;
        ensure!(
            !message.sender.address.eq_ignore_ascii_case(&owner.address),
            "{word}: the invitation is your own, another account has to send it"
        );
        let done = if word == "remove" {
            details.kind == ItemKind::Cancellation
                && try_removal(bridge, source, &message, &details).await?
        } else {
            details.kind == ItemKind::Request
                && try_answer(bridge, source, &folders, word, &message, &details).await?
        };
        if done {
            tried.push(word);
        }
    }
    let missing: Vec<&str> = TRIALS
        .into_iter()
        .filter(|word| !tried.contains(word))
        .collect();
    // A passing check must not be read as more than it is.
    if !missing.is_empty() {
        println!("        not tried: {}", missing.join(", "));
        println!(
            "        ask another account for invitations called \"{SUBJECT} <word>\", one for \
             each of these words; for \"remove\", have it cancelled"
        );
    }
    ensure!(!tried.is_empty(), "there was no invitation to try");
    Ok(())
}

/// The answer a word stands for.
fn reply(word: &str, details: &MeetingDetails) -> anyhow::Result<MeetingReply> {
    let answer = match word {
        "accept" => MeetingAnswer::Accept,
        "decline" => MeetingAnswer::Decline,
        "follow" => MeetingAnswer::Follow,
        _ => MeetingAnswer::Tentative,
    };
    ensure!(
        answer != MeetingAnswer::Follow || details.possible.follow,
        "follow: Outlook does not let this meeting be followed"
    );
    let mut reply = MeetingReply::new(answer);
    if word == "silent" {
        reply.notify = false;
        return Ok(reply);
    }
    reply.comment = COMMENT.into();
    if word == "propose" {
        ensure!(
            details.possible.propose_time,
            "propose: no other time can be proposed for this meeting"
        );
        let (start, end) = details
            .start
            .zip(details.end)
            .context("propose: the invitation has no time")?;
        reply.proposed = Some((start + LATER, end + LATER));
    }
    Ok(reply)
}

async fn try_answer(
    bridge: &dyn Bridge,
    source: &dyn MailSource,
    folders: &Folders,
    word: &str,
    message: &NewMessage,
    details: &MeetingDetails,
) -> anyhow::Result<bool> {
    if !details.possible.answer || details.standing != Standing::Unanswered {
        println!("        {word}: skipped, this invitation cannot be answered or was already");
        return Ok(false);
    }
    let calendar = details
        .calendar_item
        .as_deref()
        .with_context(|| format!("{word}: the invitation is not in the calendar"))?;
    let reply = reply(word, details)?;
    let sent = ids(source, &folders.sent).await?;
    let drafts = ids(source, &folders.drafts).await?;
    source
        .answer_meeting(&message.remote_id, &reply)
        .await
        .with_context(|| format!("{word}: answering"))?;

    let wanted = match reply.answer {
        MeetingAnswer::Accept => Standing::Accepted,
        MeetingAnswer::Tentative => Standing::Tentative,
        MeetingAnswer::Follow => Standing::Followed,
        MeetingAnswer::Decline => Standing::Declined,
    };
    let shown = std::cell::RefCell::new(Standing::Unanswered);
    until(
        &format!("{word}: the calendar does not show the answer"),
        async || {
            Ok(match meetings::calendar_standing(bridge, calendar).await {
                Ok(standing) => {
                    *shown.borrow_mut() = standing;
                    standing == wanted
                        // Whether the server tells them apart is part of what is tried.
                        || (wanted == Standing::Followed && standing == Standing::Tentative)
                }
                // A meeting that is declined leaves the calendar.
                Err(BridgeError::Service { .. }) => reply.answer == MeetingAnswer::Decline,
                Err(error) => return Err(error.into()),
            })
        },
    )
    .await?;
    println!("  ok    {word}: the calendar shows the answer");
    if wanted == Standing::Followed && *shown.borrow() != wanted {
        println!("        {word}: read back, it is a tentative answer like any other");
    }

    if reply.notify {
        until(
            &format!("{word}: no answer in the sent items"),
            async || {
                Ok(newest(source, &folders.sent).await?.iter().any(|it| {
                    !sent.contains(&it.remote_id)
                        && it.kind == Some(MessageKind::Answer)
                        && it.subject.contains(SUBJECT)
                }))
            },
        )
        .await?;
        println!(
            "  ok    {word}: the answer is in the sent items. Look at it from the other account"
        );
    } else {
        tokio::time::sleep(QUIET).await;
        for (folder, before) in [(&folders.sent, &sent), (&folders.drafts, &drafts)] {
            let left = newest(source, folder)
                .await?
                .iter()
                .any(|it| !before.contains(&it.remote_id) && it.subject.contains(SUBJECT));
            ensure!(!left, "{word}: a message was written all the same");
        }
        println!("  ok    {word}: nothing was sent, and no draft is left");
    }
    Ok(true)
}

async fn try_removal(
    bridge: &dyn Bridge,
    source: &dyn MailSource,
    message: &NewMessage,
    details: &MeetingDetails,
) -> anyhow::Result<bool> {
    let (true, Some(calendar)) = (details.possible.remove, details.calendar_item.as_deref()) else {
        println!("        remove: skipped, the meeting is not in the calendar any more");
        return Ok(false);
    };
    meetings::calendar_standing(bridge, calendar)
        .await
        .context("remove: the meeting is not in the calendar")?;
    source
        .remove_meeting(&message.remote_id)
        .await
        .context("remove: taking the meeting out")?;
    until("remove: the meeting is still in the calendar", async || {
        match meetings::calendar_standing(bridge, calendar).await {
            Ok(_) => Ok(false),
            Err(BridgeError::Service { .. }) => Ok(true),
            Err(error) => Err(error.into()),
        }
    })
    .await?;
    println!("  ok    remove: the meeting left the calendar");
    Ok(true)
}

async fn until(problem: &str, test: impl AsyncFn() -> anyhow::Result<bool>) -> anyhow::Result<()> {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !test().await? {
        if tokio::time::Instant::now() >= deadline {
            bail!("{problem}");
        }
        tokio::time::sleep(POLL).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_subject_made_for_it_is_tried() {
        assert_eq!(trial("Rustlook write check accept"), Some("accept"));
        assert_eq!(trial("Rustlook write check 2 Decline"), Some("decline"));
        assert_eq!(
            trial("Annulé : Rustlook write check remove"),
            Some("remove")
        );
        assert_eq!(trial("Rustlook write check"), None);
        assert_eq!(trial("Rustlook write check 1766920000"), None);
        assert_eq!(trial("Please accept"), None);
    }
}

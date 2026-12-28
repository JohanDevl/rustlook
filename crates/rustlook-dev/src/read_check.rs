//! `rustlook-dev read-check`: reads the real mailbox the way the app does, and says what
//! worked, in numbers only.
//!
//! It goes through the same code as Rustlook (`OwaSource`, then the sync engine into a
//! throw-away cache), so a passing check means the app can show the mailbox. Nothing of the
//! mail is printed: counts, sizes and the error codes of Outlook Web. Nothing is changed in
//! the mailbox: only reads are made, and the engine runs read-only.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::owa_source::OwaSource;
use rustlook_core::source::{BodyContent, MailSource};
use rustlook_core::store::{Event, FolderKind, Meeting, MessageKind, NewMessage, Standing, Store};

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub sign_in_timeout: Duration,
    /// How many messages of the inbox to read.
    pub messages: usize,
    /// Whether to show the sign-in window when there is no session, or to give up.
    pub sign_in: bool,
}

/// One line of the report.
fn report<T, E: std::fmt::Display>(
    step: &str,
    outcome: &Result<T, E>,
    detail: impl Fn(&T) -> String,
) {
    match outcome {
        Ok(value) => println!("  ok    {step}: {}", detail(value)),
        // Error texts of the bridge are already scrubbed of anything secret.
        Err(error) => println!("  FAIL  {step}: {error}"),
    }
}

/// `n` as a rough size, so that even the length of a text says little.
fn roughly(bytes: usize) -> &'static str {
    match bytes {
        0 => "empty",
        1..=999 => "under 1 KB",
        1000..=9_999 => "a few KB",
        10_000..=99_999 => "tens of KB",
        _ => "100 KB or more",
    }
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(options.profile_dir);
    config.kind = options.kind;
    config.browser_path = options.browser_path;
    let live = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = Arc::new(LiveBridge::new(engine::create(config), live));
    let outcome = async {
        if bridge.start().await? != SessionState::SignedIn {
            anyhow::ensure!(
                options.sign_in,
                "there is no session: run again without --no-sign-in and sign in"
            );
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(options.sign_in_timeout).await?;
        }
        checks(bridge.clone(), options.messages).await
    }
    .await;
    bridge.shutdown().await?;
    let failures = outcome?;
    if failures == 0 {
        println!("read check passed");
        Ok(())
    } else {
        anyhow::bail!("{failures} step(s) failed")
    }
}

/// Counts the `MailboxType` of the senders, as the list gives them and as the message
/// itself gives them. Returns whether both calls went through.
async fn sender_kinds(
    bridge: &dyn rustlook_bridge::bridge::Bridge,
    inbox: &str,
    page: &rustlook_core::source::MessagePage,
) -> bool {
    use rustlook_bridge::owa::{self, ews};
    use serde_json::{Value, json};

    fn tally(kinds: &mut std::collections::BTreeMap<String, usize>, item: &Value) {
        let kind = item
            .pointer("/From/Mailbox/MailboxType")
            .or_else(|| item.pointer("/Sender/Mailbox/MailboxType"))
            .and_then(Value::as_str)
            .unwrap_or("none");
        *kinds.entry(kind.to_owned()).or_default() += 1;
    }
    let shown = |kinds: &std::collections::BTreeMap<String, usize>| {
        kinds
            .iter()
            .map(|(kind, count)| format!("{kind} {count}"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut ok = true;
    let mut in_list = std::collections::BTreeMap::new();
    match bridge
        .send(owa::items::find_items_request(inbox, 0, 25))
        .await
    {
        Ok(answer) => {
            let items = ews::response_message(&answer.body)
                .ok()
                .and_then(|message| message.pointer("/RootFolder/Items"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            items.iter().for_each(|item| tally(&mut in_list, item));
        }
        Err(error) => {
            println!("  FAIL  senders in the list: {error}");
            ok = false;
        }
    }
    let ids: Vec<Value> = page
        .messages
        .iter()
        .take(25)
        .map(|message| ews::item_id(&message.remote_id))
        .collect();
    let mut in_items = std::collections::BTreeMap::new();
    let body = json!({
        "ItemShape": {
            "__type": "ItemResponseShape:#Exchange",
            "BaseShape": "IdOnly",
            "AdditionalProperties": [ews::property("From"), ews::property("Sender")],
        },
        "ItemIds": ids,
    });
    match bridge
        .send(owa::service_request(
            "GetItem",
            ews::envelope("GetItem", body),
            true,
        ))
        .await
    {
        Ok(answer) => match ews::response_messages(&answer.body) {
            Ok(messages) => {
                for message in messages {
                    if let Some(items) = message.get("Items").and_then(Value::as_array) {
                        items.iter().for_each(|item| tally(&mut in_items, item));
                    }
                }
            }
            Err(error) => {
                println!("  FAIL  senders of the messages: {error}");
                ok = false;
            }
        },
        Err(error) => {
            println!("  FAIL  senders of the messages: {error}");
            ok = false;
        }
    }
    if ok {
        println!(
            "  ok    kinds of sender: in the list {}; in the messages {}",
            shown(&in_list),
            shown(&in_items)
        );
    }
    ok
}

/// Reads the meeting of each invitation of `page`. Returns how many could not be.
async fn invitations(source: &OwaSource, page: &rustlook_core::source::MessagePage) -> usize {
    let mut meetings = Vec::new();
    let mut failures = 0;
    let invitations = page
        .messages
        .iter()
        .filter(|message| message.kind == Some(MessageKind::Invitation));
    for invitation in invitations {
        match source.meeting(&invitation.remote_id).await {
            Ok(meeting) => meetings.push(meeting),
            Err(error) => {
                println!("  FAIL  an invitation: {error}");
                failures += 1;
            }
        }
    }
    let count = |test: &dyn Fn(&Meeting) -> bool| meetings.iter().filter(|it| test(it)).count();
    println!(
        "  ok    invitations: {} read; with a time {}, with a place {}, with a link to join {}, answered {}, that can be answered {}, that can be followed {}",
        meetings.len(),
        count(&|it| it.start.is_some() && it.end.is_some()),
        count(&|it| !it.location.is_empty()),
        count(&|it| it.join_url.is_some()),
        count(&|it| it.standing != Standing::Unanswered),
        count(&|it| it.can_answer),
        count(&|it| it.can_follow),
    );
    failures
}

/// Reads the calendar of the last and next two weeks, and opens one event of it. Returns how
/// many of the two could not be done.
async fn calendar(source: &OwaSource) -> usize {
    const TWO_WEEKS: i64 = 14 * 24 * 60 * 60 * 1000;
    let now = jiff::Timestamp::now().as_millisecond();
    let events = source.events(now - TWO_WEEKS, now + TWO_WEEKS).await;
    report("calendar of four weeks", &events, |events| {
        let count = |test: &dyn Fn(&Event) -> bool| events.iter().filter(|it| test(it)).count();
        format!(
            "{} events; all day {}, repeated {}, cancelled {}, with a place {}, with an organizer {}, that end before they start {}, outside the weeks asked for {}",
            events.len(),
            count(&|it| it.all_day),
            count(&|it| it.recurring),
            count(&|it| it.cancelled),
            count(&|it| !it.location.is_empty()),
            count(&|it| !it.organizer.address.is_empty()),
            count(&|it| it.end < it.start),
            count(&|it| it.end < now - TWO_WEEKS || it.start > now + TWO_WEEKS),
        )
    });
    let Ok(events) = events else {
        return 1;
    };
    // A meeting says more than an appointment: take one if there is one.
    let Some(event) = events.iter().find(|event| event.meeting).or(events.first()) else {
        println!("  --    an event: none in these weeks");
        return 0;
    };
    let details = source.event(&event.remote_id).await;
    report("an event", &details, |details| {
        let (kind, length) = match &details.notes {
            BodyContent::Html(html) => ("HTML", html.len()),
            BodyContent::Text(text) => ("text", text.len()),
        };
        format!(
            "{} people invited; {kind} notes, {}; a link to join: {}",
            details.attendees.len(),
            roughly(length),
            if details.join_url.is_some() {
                "yes"
            } else {
                "no"
            }
        )
    });
    usize::from(details.is_err())
}

async fn checks(bridge: Arc<LiveBridge>, messages: usize) -> anyhow::Result<usize> {
    println!("read check on the signed-in mailbox (numbers only, nothing is changed)");
    let mut failures = 0;
    let source = Arc::new(OwaSource::new(bridge.clone()));

    // Each call of the source on its own first, so that a failure names the call.
    let mailbox = source.mailbox().await;
    report("owner", &mailbox, |mailbox| {
        format!(
            "name {}, address {}",
            if mailbox.display_name.is_empty() {
                "missing"
            } else {
                "present"
            },
            if mailbox.address.contains('@') {
                "present"
            } else {
                "missing"
            }
        )
    });
    failures += usize::from(mailbox.is_err());

    let folders = source.folders().await;
    report("folders", &folders, |folders| {
        let known = folders
            .iter()
            .filter(|folder| folder.kind != FolderKind::Custom)
            .count();
        let nested = folders
            .iter()
            .filter(|folder| folder.parent_remote_id.is_some())
            .count();
        format!(
            "{} mail folders, {known} well-known, {nested} nested",
            folders.len()
        )
    });
    failures += usize::from(folders.is_err());
    let inbox = folders
        .as_ref()
        .ok()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder.kind == FolderKind::Inbox)
        })
        .map(|folder| folder.remote_id.clone());
    let Some(inbox) = inbox else {
        println!("  FAIL  inbox: not found among the folders");
        return Ok(failures + 1);
    };

    let page = source.messages(&inbox, 0, messages).await;
    report("inbox list", &page, |page| {
        let count = |test: &dyn Fn(&NewMessage) -> bool| {
            page.messages.iter().filter(|message| test(message)).count()
        };
        format!(
            "{} messages; with sender address {}, with date {}, with subject {}, with preview {}, with conversation {}, unread {}, with attachments {}, from a colleague {}",
            page.messages.len(),
            count(&|message| message.sender.address.contains('@')),
            count(&|message| message.received_at.is_some()),
            count(&|message| !message.subject.is_empty()),
            count(&|message| !message.preview.is_empty()),
            count(&|message| message.conversation_id.is_some()),
            count(&|message| !message.is_read),
            count(&|message| message.has_attachments),
            count(&|message| message.sender_internal),
        )
    });
    failures += usize::from(page.is_err());
    if let Ok(page) = &page {
        failures += invitations(&source, page).await;
    }
    failures += calendar(&source).await;

    // What the server says of senders: a mailbox of the organization's directory or an
    // outside address. Pictures of colleagues' signatures load on that. Counts only.
    if let Ok(page) = &page {
        failures += usize::from(!sender_kinds(&*bridge, &inbox, page).await);
    }

    if let Ok(page) = &page {
        // The newest message, and the newest one with a file if there is one.
        let with_file = page.messages.iter().find(|message| message.has_attachments);
        for (label, message) in [
            ("newest message", page.messages.first()),
            ("message with a file", with_file),
        ] {
            let Some(message) = message else {
                println!("  --    {label}: none in this page");
                continue;
            };
            let body = source.body(&message.remote_id).await;
            report(label, &body, |body| {
                let (kind, length) = match &body.content {
                    rustlook_core::source::BodyContent::Html(html) => ("HTML", html.len()),
                    rustlook_core::source::BodyContent::Text(text) => ("text", text.len()),
                };
                let recipients = body.recipients.as_ref().map_or(0, |recipients| {
                    recipients.to.len() + recipients.cc.len() + recipients.bcc.len()
                });
                let inline = body
                    .attachments
                    .iter()
                    .filter(|file| file.is_inline)
                    .count();
                format!(
                    "{kind} body, {}; {recipients} recipients with address; {} attachments, {inline} inline",
                    roughly(length),
                    body.attachments.len()
                )
            });
            failures += usize::from(body.is_err());
        }
    }

    if let Ok(page) = &page {
        // A picture shown in the text of a message, if one of the newest messages has one.
        let mut picture = None;
        for message in page.messages.iter().take(8) {
            if let Ok(body) = source.body(&message.remote_id).await
                && let Some(file) = body.attachments.into_iter().find(|file| file.is_inline)
            {
                picture = Some((message.remote_id.clone(), file));
                break;
            }
        }
        match picture {
            Some((message, file)) => {
                let bytes = source.attachment(&message, &file.remote_id).await;
                report("picture of a message", &bytes, |bytes| {
                    let known = bytes.starts_with(b"\x89PNG")
                        || bytes.starts_with(b"\xff\xd8")
                        || bytes.starts_with(b"GIF8")
                        || bytes.starts_with(b"BM")
                        || bytes.get(8..12) == Some(b"WEBP");
                    format!(
                        "{}; a picture format: {}",
                        roughly(bytes.len()),
                        if known { "yes" } else { "not recognized" }
                    )
                });
                failures += usize::from(bytes.is_err());
            }
            None => println!("  --    picture of a message: none in the newest messages"),
        }

        // The search of the whole mailbox: a word of a subject must find its message again,
        // under the id the message list knows it by. The newest messages may not be indexed
        // yet, so several are tried.
        let mut tried = 0;
        let mut found_again = 0;
        let mut results = 0;
        let mut shown = 0;
        let mut same_length = true;
        let mut twins: Vec<String> = Vec::new();
        let mut failed = None;
        for message in page.messages.iter().take(6) {
            let Some(word) = message
                .subject
                .split(|character: char| !character.is_alphanumeric())
                .find(|word| word.chars().count() >= 5)
            else {
                continue;
            };
            tried += 1;
            match source.search(word, 50).await {
                Ok(found) => {
                    results += found.len();
                    shown += folders.as_ref().map_or(0, |folders| {
                        found
                            .iter()
                            .filter(|found| {
                                folders
                                    .iter()
                                    .any(|folder| folder.remote_id == found.folder_remote_id)
                            })
                            .count()
                    });
                    same_length &= found
                        .iter()
                        .all(|found| found.message.remote_id.len() == message.remote_id.len());
                    found_again += usize::from(
                        found
                            .iter()
                            .any(|found| found.message.remote_id == message.remote_id),
                    );
                    // The same message under another id would show here.
                    if let Some(twin) = found.iter().find(|found| {
                        if found.message.remote_id == message.remote_id {
                            return false;
                        }
                        // The search dates messages to a fraction of a second.
                        let second = |at: Option<i64>| at.map(|at| at.div_euclid(1000));
                        second(found.message.received_at) == second(message.received_at)
                            && found
                                .message
                                .sender
                                .address
                                .eq_ignore_ascii_case(&message.sender.address)
                    }) {
                        let (ours, theirs) = (&message.remote_id, &twin.message.remote_id);
                        let prefix = ours
                            .chars()
                            .zip(theirs.chars())
                            .take_while(|(left, right)| left == right)
                            .count();
                        let suffix = ours
                            .chars()
                            .rev()
                            .zip(theirs.chars().rev())
                            .take_while(|(left, right)| left == right)
                            .count();
                        let between = |id: &str| -> String {
                            id.chars()
                                .skip(prefix)
                                .take(id.len().saturating_sub(prefix + suffix))
                                .collect()
                        };
                        twins.push(format!(
                            "same date and sender, ids share {prefix} first and {suffix} last characters of {} and {}; in between: {:?} in the list, {:?} in the search",
                            ours.len(),
                            theirs.len(),
                            between(ours),
                            between(theirs)
                        ));
                    }
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        match failed {
            Some(error) => {
                println!("  FAIL  server search: {error}");
                failures += 1;
            }
            None if tried == 0 => println!("  --    server search: no word to search for"),
            None => {
                println!(
                    "  {}  server search: {tried} searches, {results} results, {shown} in a folder Rustlook shows; found its own message again: {found_again} of {tried}; ids of the same length as the list's: {}",
                    if found_again > 0 { "ok  " } else { "FAIL" },
                    if same_length { "yes" } else { "NO" }
                );
                for twin in &twins {
                    println!("        {twin}");
                }
                failures += usize::from(found_again == 0);
            }
        }
    }

    // The directory, as the recipient fields ask it: the first letters of the owner's name
    // must at least find people, each with an address.
    if let Ok(mailbox) = &mailbox {
        let start: String = mailbox.display_name.chars().take(2).collect();
        let people = source.find_people(&start, 6).await;
        report("directory", &people, |people| {
            let with_address = people
                .iter()
                .filter(|person| person.address.contains('@'))
                .count();
            format!("{} people, {with_address} with an address", people.len())
        });
        failures += usize::from(people.is_err());
    }

    // Then the whole path of the app: sync into a cache that is thrown away afterwards.
    let store = Arc::new(Store::open_in_memory().context("no in-memory cache")?);
    let sync = SyncOptions {
        initial_inbox_messages: messages,
        initial_folder_messages: 0,
        ..SyncOptions::default()
    };
    let engine = MailEngine::new(store.clone(), source, sync).read_only();
    let synced = async {
        let account = engine.identify().await?;
        let report = engine.sync(account.id).await?;
        Ok::<_, rustlook_core::engine::EngineError>((account.id, report))
    }
    .await;
    report("sync into a cache", &synced, |(account, _)| {
        let folders = store.folders(*account).unwrap_or_default();
        let cached: i64 = folders
            .iter()
            .map(|folder| store.count_messages(folder.id).unwrap_or(0))
            .sum();
        format!("{} folders and {cached} messages cached", folders.len())
    });
    failures += usize::from(synced.is_err());

    // Opening the messages, as the app does: the message says whether its sender is a
    // colleague, whose remote pictures (a signature's logo) then show. Counts only.
    if let Ok((account, _)) = &synced {
        let inbox = store
            .folders(*account)
            .unwrap_or_default()
            .into_iter()
            .find(|folder| folder.kind == FolderKind::Inbox);
        let listed = inbox
            .and_then(|inbox| store.messages_in_folder(inbox.id, 25, 0).ok())
            .unwrap_or_default();
        let mut opened = 0;
        let mut failed = None;
        for message in &listed {
            match engine.body(message.id).await {
                Ok(_) => opened += 1,
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        let outcome = match failed {
            Some(error) => Err(error),
            None => Ok(opened),
        };
        report("opened messages", &outcome, |opened| {
            let colleagues = listed
                .iter()
                .filter_map(|message| store.message(message.id).ok().flatten())
                .filter(|message| message.sender_internal)
                .count();
            format!("{opened} opened, {colleagues} from a colleague")
        });
        failures += usize::from(outcome.is_err());
    }

    // Photos, as the list asks for them: the senders of the inbox. Only counts are told.
    if let Ok((account, _)) = &synced {
        let inbox = store
            .folders(*account)
            .unwrap_or_default()
            .into_iter()
            .find(|folder| folder.kind == FolderKind::Inbox);
        let mut senders: Vec<String> = inbox
            .and_then(|inbox| store.messages_in_folder(inbox.id, 200, 0).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|message| message.sender.address.to_lowercase())
            .filter(|address| address.contains('@'))
            .collect();
        senders.sort();
        senders.dedup();
        senders.truncate(12);
        let mut photos = Vec::new();
        let mut failed = None;
        for address in &senders {
            match engine.photo(*account, address).await {
                Ok(photo) => photos.push(photo),
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        let outcome = match failed {
            Some(error) => Err(error),
            None => Ok(photos),
        };
        report("photos", &outcome, |photos| {
            let found: Vec<&Vec<u8>> = photos.iter().flatten().collect();
            let largest = found.iter().map(|photo| photo.len()).max().unwrap_or(0);
            format!(
                "{} people asked, {} with a photo, the largest {}",
                photos.len(),
                found.len(),
                roughly(largest)
            )
        });
        failures += usize::from(outcome.is_err());
    }
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_only_told_roughly() {
        assert_eq!(roughly(0), "empty");
        assert_eq!(roughly(512), "under 1 KB");
        assert_eq!(roughly(4_096), "a few KB");
        assert_eq!(roughly(50_000), "tens of KB");
        assert_eq!(roughly(5_000_000), "100 KB or more");
    }
}

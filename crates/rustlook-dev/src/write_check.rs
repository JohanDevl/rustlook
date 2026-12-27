//! `rustlook-dev write-check`: tries the requests that change a mailbox, on a message the
//! tool creates itself, and checks each effect by reading the mailbox again.
//!
//! This is how a kind of write gets proven before the app is allowed to make it. Nothing of
//! the user's mail is touched: every step acts on one draft the tool creates, addressed to
//! the owner of the mailbox, with a subject that says what it is. Each kind of write needs
//! its own flag on the command line, which is the owner's consent for it:
//!
//! - `--drafts`: creates the draft, edits it, and throws it away at the end;
//! - `--marks`: marks that draft unread and read, flags and unflags it;
//! - `--moves`: moves that draft to the archive and back, and deletes what the check left
//!   (to the deleted items, never for good);
//! - `--send-to-self`: sends that draft, to the owner of the mailbox only;
//! - `--attachments`: adds a small text file the check writes to that draft, twice (the
//!   second time must add nothing); with `--send-to-self` it goes with the message;
//! - `--replies`, with `--send-to-self`: replies to the message that arrived, to its sender
//!   and to all, and forwards it, always to the owner only; sends the reply, throws the other
//!   two away.
//! - `--settings`: changes one harmless setting of Outlook in each area, and puts it back;
//! - `--automatic-replies`: the same for the automatic replies, which have to be off and stay so;
//! - `--meetings`: answers the invitations another account sent for this, see
//!   [`crate::meeting_trial`]. The answers go to that account, the only mail of a check that
//!   leaves for somebody else.
//!
//! The last three work without the draft.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};
use rustlook_core::compose::{ComposeKind, Draft, DraftAttachment, forward_subject, reply_subject};
use rustlook_core::owa_source::{OwaSource, Writes};
use rustlook_core::source::{BodyContent, MailSource, Mailbox};
use rustlook_core::store::{FolderKind, NewFolder, NewMessage, Recipient};

use crate::{meeting_trial, settings_trial};

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub sign_in_timeout: Duration,
    pub sign_in: bool,
    /// The kinds of writes the owner of the mailbox agreed to try.
    pub writes: Writes,
    /// Also replies to and forwards the message sent to oneself.
    pub threaded_replies: bool,
    /// Only counts what earlier checks left in the mailbox. Reads, changes nothing.
    pub leftovers: bool,
    /// Moves what earlier checks left to the deleted items. Needs the right to move.
    pub clean: bool,
}

/// What every message of a check starts its subject with.
const SUBJECT_PREFIX: &str = "Rustlook write check";

/// The name of the file the check attaches.
const ATTACHMENT_NAME: &str = "rustlook-write-check.txt";

/// How long a message sent to oneself gets to arrive.
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_secs(3);

fn step(text: &str) {
    println!("  ok    {text}");
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

struct Check {
    source: Arc<OwaSource>,
    folders: Vec<NewFolder>,
}

impl Check {
    fn folder(&self, kind: FolderKind) -> anyhow::Result<&str> {
        self.folders
            .iter()
            .find(|folder| folder.kind == kind)
            .map(|folder| folder.remote_id.as_str())
            .with_context(|| format!("the mailbox has no {} folder", kind.as_str()))
    }

    /// The message with this id among the newest of a folder.
    async fn find(&self, kind: FolderKind, remote_id: &str) -> anyhow::Result<Option<NewMessage>> {
        let page = self.source.messages(self.folder(kind)?, 0, 50).await?;
        Ok(page
            .messages
            .into_iter()
            .find(|message| message.remote_id == remote_id))
    }

    /// The message with this subject among the newest of a folder.
    async fn find_subject(
        &self,
        kind: FolderKind,
        subject: &str,
    ) -> anyhow::Result<Option<NewMessage>> {
        let page = self.source.messages(self.folder(kind)?, 0, 50).await?;
        Ok(page
            .messages
            .into_iter()
            .find(|message| message.subject == subject))
    }

    /// Reads the draft again and checks what the last request should have changed.
    async fn expect(
        &self,
        remote_id: &str,
        what: &str,
        test: impl Fn(&NewMessage) -> bool,
    ) -> anyhow::Result<()> {
        let message = self
            .find(FolderKind::Drafts, remote_id)
            .await?
            .with_context(|| format!("{what}: the draft is not in the Drafts folder any more"))?;
        ensure!(
            test(&message),
            "{what}: the mailbox does not show the change"
        );
        step(what);
        Ok(())
    }

    /// Waits until a message sent to oneself has left the drafts and arrived. Returns it and
    /// its copy in the sent items.
    async fn delivered(&self, subject: &str) -> anyhow::Result<(NewMessage, NewMessage)> {
        // Sending is not instant: the draft leaves its folder, the message arrives and the
        // copy is filed a moment later, in no fixed order.
        let deadline = tokio::time::Instant::now() + DELIVERY_TIMEOUT;
        let (mut left_drafts, mut received, mut sent) = (false, None, None);
        loop {
            if !left_drafts {
                left_drafts = self
                    .find_subject(FolderKind::Drafts, subject)
                    .await?
                    .is_none();
            }
            if received.is_none() {
                received = self.find_subject(FolderKind::Inbox, subject).await?;
            }
            if sent.is_none() {
                sent = self.find_subject(FolderKind::Sent, subject).await?;
            }
            if left_drafts && let (Some(received), Some(sent)) = (&received, &sent) {
                return Ok((received.clone(), sent.clone()));
            }
            if tokio::time::Instant::now() >= deadline {
                ensure!(left_drafts, "the sent draft is still in the Drafts folder");
                ensure!(
                    received.is_some(),
                    "the message sent to yourself did not arrive in the inbox in time"
                );
                ensure!(sent.is_some(), "no copy was kept in the sent items");
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

/// What the quoted original says in the answers of the check, to count it in what the server
/// keeps.
const QUOTE_MARK: &str = "quoted once by rustlook-dev";

/// The end of the body of the test message, which no answer of the check repeats: found in an
/// answer, it says that the server wrote a quote of its own.
const ORIGINAL_MARK: &str = "It can be deleted.";

/// Whether an answer says what the check wrote, and nothing the server added.
fn check_quote(content: &BodyContent, name: &str) -> anyhow::Result<()> {
    let BodyContent::Html(html) = content else {
        bail!("{name} is not in HTML");
    };
    ensure!(
        html.matches(QUOTE_MARK).count() == 1,
        "{name} does not quote its original once"
    );
    ensure!(
        !html.contains(ORIGINAL_MARK),
        "Outlook Web added a quote of its own to {name}"
    );
    Ok(())
}

/// Answers the message the check received from itself in each way, and forwards it. Every
/// answer is a draft addressed to the owner of the mailbox only. The reply is sent, the others
/// are thrown away. Returns the ids of the reply, as received and as sent.
async fn check_replies(
    check: &Check,
    owner: &Mailbox,
    original: &NewMessage,
    with_file: bool,
) -> anyhow::Result<Vec<String>> {
    ensure!(
        original.conversation_id.is_some(),
        "the message that arrived has no conversation"
    );
    let me = Recipient::new(owner.display_name.clone(), owner.address.clone());
    let is_me = |people: &[Recipient]| matches!(people, [only] if only.address.eq_ignore_ascii_case(&owner.address));
    let mut sent_ids = Vec::new();
    for (kind, name) in [
        (ComposeKind::ReplyAll, "a reply to all"),
        (ComposeKind::Forward, "a forward"),
        (ComposeKind::Reply, "a reply"),
    ] {
        let mut draft = Draft::new();
        draft.kind = kind;
        draft.reference = Some(original.remote_id.clone());
        // Not where an answer goes by itself: the server must add nobody on its own.
        draft.cc = vec![me.clone()];
        draft.subject = match kind {
            ComposeKind::Forward => forward_subject(&original.subject),
            _ => reply_subject(&original.subject),
        };
        draft.body = "This answer was written by `rustlook-dev write-check`.".into();
        draft.quote = Some(format!("<hr><blockquote>{QUOTE_MARK}</blockquote>"));
        let saved = check
            .source
            .save_draft(&draft.outgoing(0))
            .await
            .with_context(|| format!("saving {name}"))?;
        let id = saved.remote_id.clone();
        ensure!(
            saved.threaded,
            "Outlook Web refused to make {name} from its original (the log says why); it was \
             saved as a new message, which is in your drafts"
        );
        check
            .expect(&id, &format!("{name} is made from its original"), |saved| {
                saved.is_draft
                    && saved.subject == draft.subject
                    && saved.conversation_id == original.conversation_id
            })
            .await?;
        let details = check.source.body(&id).await.context("reading it back")?;
        let people = details.recipients.clone().unwrap_or_default();
        ensure!(
            people.to.is_empty() && is_me(&people.cc) && people.bcc.is_empty(),
            "{name} has other recipients than those it was given"
        );
        check_quote(&details.content, name)?;
        let files: Vec<&str> = details
            .attachments
            .iter()
            .filter(|file| !file.is_inline)
            .map(|file| file.name.as_str())
            .collect();
        let carried: Vec<&str> = saved
            .carried
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        ensure!(
            files == carried,
            "{name} has {} file(s) where {} were expected",
            files.len(),
            carried.len()
        );
        ensure!(
            kind != ComposeKind::Forward || !with_file || files == [ATTACHMENT_NAME],
            "the forward did not take the file of its original along"
        );
        step(&format!(
            "{name} keeps its own recipients, quotes once and has {} file(s)",
            files.len()
        ));

        // Taking a recipient out must hold: the send writes the recipients the same way.
        draft.remote_id = Some(id.clone());
        draft.change_key = saved.change_key;
        draft.to = vec![me.clone()];
        draft.cc = Vec::new();
        let saved = check
            .source
            .save_draft(&draft.outgoing(0))
            .await
            .with_context(|| format!("editing {name}"))?;
        ensure!(saved.remote_id == id, "editing {name} gave it another id");
        draft.change_key = saved.change_key;
        let details = check.source.body(&id).await.context("reading it back")?;
        check_quote(&details.content, name)?;
        let people = details.recipients.unwrap_or_default();
        ensure!(
            is_me(&people.to) && people.cc.is_empty() && people.bcc.is_empty(),
            "a recipient taken out of {name} is still there"
        );
        step(&format!("{name} is edited, recipients taken out included"));

        if kind != ComposeKind::Reply {
            check
                .source
                .discard_draft(&id)
                .await
                .with_context(|| format!("discarding {name}"))?;
            continue;
        }
        check
            .source
            .send_draft(&draft.outgoing(0))
            .await
            .context("sending the reply")?;
        let (received, sent) = check.delivered(&draft.subject).await?;
        ensure!(
            received.conversation_id == original.conversation_id
                && sent.conversation_id == original.conversation_id,
            "the reply is not in the conversation of its original"
        );
        let arrived = check
            .source
            .body(&received.remote_id)
            .await
            .context("reading the reply that arrived")?;
        check_quote(&arrived.content, "the reply that arrived")?;
        step("the reply is sent and arrives in the conversation of its original");
        sent_ids.extend([received.remote_id, sent.remote_id]);
    }
    Ok(sent_ids)
}

/// Whether a check wrote the message with this subject: a test message, or an answer to one.
fn is_from_a_check(subject: &str) -> bool {
    let subject = ["RE: ", "FW: "]
        .iter()
        .find_map(|prefix| subject.strip_prefix(prefix))
        .unwrap_or(subject);
    subject.starts_with(SUBJECT_PREFIX)
}

/// Counts the messages earlier checks left, folder by folder. Reads only.
async fn leftovers(bridge: Arc<LiveBridge>) -> anyhow::Result<()> {
    let source = Arc::new(OwaSource::new(bridge));
    let check = Check {
        folders: source.folders().await.context("folders")?,
        source,
    };
    println!("messages of earlier write checks, among the 50 newest of each folder:");
    for (kind, name) in [
        (FolderKind::Drafts, "drafts"),
        (FolderKind::Inbox, "inbox"),
        (FolderKind::Sent, "sent items"),
        (FolderKind::Archive, "archive"),
        (FolderKind::Deleted, "deleted items"),
    ] {
        let Ok(folder) = check.folder(kind) else {
            continue;
        };
        let page = check.source.messages(folder, 0, 50).await?;
        let found: Vec<&NewMessage> = page
            .messages
            .iter()
            .filter(|message| is_from_a_check(&message.subject))
            .collect();
        let drafts = found.iter().filter(|message| message.is_draft).count();
        println!("  {name}: {} ({drafts} still drafts)", found.len());
    }
    Ok(())
}

/// Moves the messages earlier checks left in the folders to the deleted items. Only
/// messages whose subject starts as the checks write it are touched.
async fn clean(bridge: Arc<LiveBridge>, writes: Writes) -> anyhow::Result<()> {
    let source = Arc::new(OwaSource::new(bridge).allowing(writes));
    let check = Check {
        folders: source.folders().await.context("folders")?,
        source: source.clone(),
    };
    let mut left: Vec<String> = Vec::new();
    for kind in [
        FolderKind::Drafts,
        FolderKind::Inbox,
        FolderKind::Sent,
        FolderKind::Archive,
    ] {
        let Ok(folder) = check.folder(kind) else {
            continue;
        };
        let page = source.messages(folder, 0, 50).await?;
        left.extend(
            page.messages
                .into_iter()
                .filter(|message| is_from_a_check(&message.subject))
                .map(|message| message.remote_id),
        );
    }
    if left.is_empty() {
        println!("nothing left by earlier write checks");
        return Ok(());
    }
    source
        .delete_messages(&left)
        .await
        .context("deleting what earlier checks left")?;
    println!(
        "{} message(s) of earlier write checks moved to the deleted items",
        left.len()
    );
    Ok(())
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let writes = options.writes;
    ensure!(
        !options.clean || writes.moves,
        "--clean moves messages to the deleted items: --moves is needed"
    );
    ensure!(
        writes.drafts
            || options.leftovers
            || options.clean
            || writes
                == Writes {
                    settings: writes.settings,
                    replies: writes.replies,
                    meetings: writes.meetings,
                    ..Writes::NONE
                }
                && writes != Writes::NONE,
        "this check works on a draft the tool creates: --drafts is needed"
    );
    ensure!(
        !options.threaded_replies || writes.send,
        "--replies answers the message the check sends to yourself: --send-to-self is needed"
    );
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
            ensure!(
                options.sign_in,
                "there is no session: run again without --no-sign-in and sign in"
            );
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(options.sign_in_timeout).await?;
        }
        if options.leftovers {
            leftovers(bridge.clone()).await
        } else if options.clean {
            clean(bridge.clone(), writes).await
        } else {
            if writes.drafts {
                checks(bridge.clone(), writes, options.threaded_replies).await?;
            }
            let keys = settings_trial::keys(writes.settings, writes.replies);
            if !keys.is_empty() {
                println!("settings: one of each area is changed, then put back.");
                let source = OwaSource::new(bridge.clone()).allowing(writes);
                settings_trial::run(&*bridge, &source, &keys).await?;
            }
            if writes.meetings {
                println!("meetings: only invitations made for this check are answered.");
                let source = OwaSource::new(bridge.clone()).allowing(writes);
                meeting_trial::run(&*bridge, &source).await?;
            }
            println!("write check passed");
            Ok(())
        }
    }
    .await;
    bridge.shutdown().await?;
    outcome
}

async fn checks(bridge: Arc<LiveBridge>, writes: Writes, replies: bool) -> anyhow::Result<()> {
    let kinds: Vec<&str> = [
        (writes.drafts, "drafts"),
        (writes.marks, "marks"),
        (writes.moves, "moves"),
        (writes.send, "sending to yourself"),
        (writes.attachments, "files"),
        (replies, "replies"),
    ]
    .iter()
    .filter_map(|(allowed, name)| allowed.then_some(*name))
    .collect();
    println!(
        "write check on the signed-in mailbox: {}. Only messages made by this check are touched.",
        kinds.join(", ")
    );
    let source = Arc::new(
        OwaSource::new(bridge)
            .allowing(writes)
            .threading_replies(replies),
    );
    let owner = source.mailbox().await.context("who owns the mailbox")?;
    ensure!(owner.address.contains('@'), "the mailbox gave no address");
    let check = Check {
        folders: source.folders().await.context("folders")?,
        source: source.clone(),
    };
    let subject = format!("{SUBJECT_PREFIX} {}", now_seconds());
    println!("        the test message is \"{subject}\"");

    // Drafts: create, then edit.
    let mut draft = Draft::new();
    draft.to = vec![Recipient::new(
        owner.display_name.clone(),
        owner.address.clone(),
    )];
    draft.subject = format!("{subject} (first save)");
    draft.body = format!("This message was written by `rustlook-dev write-check`. {ORIGINAL_MARK}");
    let saved = source
        .save_draft(&draft.outgoing(0))
        .await
        .context("creating the draft")?;
    draft.remote_id = Some(saved.remote_id.clone());
    draft.change_key = saved.change_key;
    let mut id = saved.remote_id;
    check
        .expect(&id, "a draft is created in the Drafts folder", |message| {
            message.is_draft && message.subject.ends_with("(first save)")
        })
        .await?;

    draft.subject = subject.clone();
    let saved = source
        .save_draft(&draft.outgoing(0))
        .await
        .context("editing the draft")?;
    ensure!(
        saved.remote_id == id,
        "editing the draft gave it another id"
    );
    draft.change_key = saved.change_key;
    check
        .expect(&id, "the draft is edited in place", |message| {
            message.subject == subject
        })
        .await?;

    // Files: a small text file the check writes, added to the draft twice.
    let files = tempfile::tempdir().context("no temporary folder for the file")?;
    if writes.attachments {
        let path = files.path().join(ATTACHMENT_NAME);
        std::fs::write(
            &path,
            "This file was attached by rustlook-dev write-check. It can be deleted.\n",
        )
        .context("writing the test file")?;
        draft.attachments =
            vec![DraftAttachment::from_path(&path).context("describing the test file")?];
        draft.change_key = source
            .attach_files(&draft.outgoing(0))
            .await
            .context("adding the file to the draft")?;
        let count = |details: &rustlook_core::source::FetchedBody| {
            details
                .attachments
                .iter()
                .filter(|file| !file.is_inline && file.name == ATTACHMENT_NAME && file.size > 0)
                .count()
        };
        let details = source.body(&id).await.context("reading the draft back")?;
        ensure!(
            count(&details) == 1,
            "the draft does not have the file once: {} found",
            count(&details)
        );
        step("a file is added to the draft");
        draft.change_key = source
            .attach_files(&draft.outgoing(0))
            .await
            .context("adding the file again")?;
        let details = source.body(&id).await.context("reading the draft back")?;
        ensure!(
            count(&details) == 1,
            "adding the file again changed the draft: {} found",
            count(&details)
        );
        step("adding it again adds nothing");
    }

    if writes.marks {
        let ids = [id.clone()];
        source
            .set_read(&ids, false)
            .await
            .context("marking unread")?;
        check
            .expect(&id, "it is marked unread", |message| !message.is_read)
            .await?;
        source.set_read(&ids, true).await.context("marking read")?;
        check
            .expect(&id, "it is marked read", |message| message.is_read)
            .await?;
        source.set_flagged(&ids, true).await.context("flagging")?;
        check
            .expect(&id, "it is flagged", |message| message.is_flagged)
            .await?;
        source
            .set_flagged(&ids, false)
            .await
            .context("unflagging")?;
        check
            .expect(&id, "its flag is cleared", |message| !message.is_flagged)
            .await?;
        // The marks changed the version of the draft: the next save must not be refused.
        draft.change_key = None;
    }

    if writes.moves {
        let archive = check.folder(FolderKind::Archive)?.to_owned();
        let drafts = check.folder(FolderKind::Drafts)?.to_owned();
        let moved = source
            .move_messages(std::slice::from_ref(&id), &archive)
            .await
            .context("moving to the archive")?;
        let in_archive = match moved.into_iter().next().flatten() {
            Some(new_id) => new_id,
            None => {
                check
                    .find_subject(FolderKind::Archive, &subject)
                    .await?
                    .context("the moved draft is not in the archive")?
                    .remote_id
            }
        };
        ensure!(
            check
                .find(FolderKind::Archive, &in_archive)
                .await?
                .is_some(),
            "the moved draft is not in the archive"
        );
        ensure!(
            check
                .find_subject(FolderKind::Drafts, &subject)
                .await?
                .is_none(),
            "the moved draft is still in the Drafts folder"
        );
        step(if in_archive == id {
            "it is moved to the archive, under the same id"
        } else {
            "it is moved to the archive, under a new id"
        });
        let back = source
            .move_messages(std::slice::from_ref(&in_archive), &drafts)
            .await
            .context("moving back to the drafts")?;
        id = match back.into_iter().next().flatten() {
            Some(new_id) => new_id,
            None => {
                check
                    .find_subject(FolderKind::Drafts, &subject)
                    .await?
                    .context("the draft did not come back to the Drafts folder")?
                    .remote_id
            }
        };
        check
            .expect(&id, "it is moved back to the Drafts folder", |_| true)
            .await?;
        draft.remote_id = Some(id.clone());
        draft.change_key = None;
    }

    if writes.send {
        source
            .send_draft(&draft.outgoing(0))
            .await
            .context("sending the draft")?;
        step("Outlook Web accepted the draft for sending");
        let (received, sent) = check.delivered(&subject).await?;
        step("the draft left the Drafts folder");
        ensure!(
            received.sender.address.eq_ignore_ascii_case(&owner.address),
            "the message that arrived was not sent by the owner of the mailbox"
        );
        ensure!(
            !received.is_draft,
            "the message that arrived is still a draft"
        );
        step("it arrives in the inbox, from yourself");
        if writes.attachments {
            let arrived = source
                .body(&received.remote_id)
                .await
                .context("reading the message that arrived")?;
            ensure!(
                arrived
                    .attachments
                    .iter()
                    .any(|file| file.name == ATTACHMENT_NAME && !file.is_inline),
                "the message arrived without its file"
            );
            step("it arrives with its file");
        }
        step("a copy is kept in the sent items");
        let answers = if replies {
            check_replies(&check, &owner, &received, writes.attachments).await?
        } else {
            Vec::new()
        };

        if writes.moves {
            let mut leftovers = vec![received.remote_id, sent.remote_id];
            leftovers.extend(answers);
            source
                .delete_messages(&leftovers)
                .await
                .context("deleting the test messages")?;
            ensure!(
                check
                    .find_subject(FolderKind::Inbox, &subject)
                    .await?
                    .is_none()
                    && check
                        .find_subject(FolderKind::Sent, &subject)
                        .await?
                        .is_none(),
                "the deleted test messages are still in their folders"
            );
            ensure!(
                check
                    .find_subject(FolderKind::Deleted, &subject)
                    .await?
                    .is_some(),
                "the deleted test messages are not in the deleted items"
            );
            step("the test messages are deleted: they are in the deleted items");
        } else {
            println!(
                "        left in place: the test messages in your inbox and their copies in the sent items"
            );
        }
    } else {
        // Nothing was sent: the draft is thrown away, which the right to write drafts covers.
        source
            .discard_draft(&id)
            .await
            .context("discarding the draft")?;
        ensure!(
            check
                .find_subject(FolderKind::Drafts, &subject)
                .await?
                .is_none(),
            "the discarded draft is still in the Drafts folder"
        );
        ensure!(
            check
                .find_subject(FolderKind::Deleted, &subject)
                .await?
                .is_some(),
            "the discarded draft is not in the deleted items"
        );
        step("the draft is discarded: it is in the deleted items");
    }
    // A passing check must not be read as more than it is.
    let skipped: Vec<&str> = [
        (writes.marks, "marks"),
        (writes.moves, "moves"),
        (writes.send, "sending"),
        (writes.attachments, "files"),
        (replies, "replies"),
    ]
    .iter()
    .filter_map(|(tried, name)| (!tried).then_some(*name))
    .collect();
    if !skipped.is_empty() {
        println!("        not tried: {}", skipped.join(", "));
    }
    Ok(())
}

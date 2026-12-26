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
//! - `--settings`: changes one harmless setting of Outlook in each area, and puts it back;
//! - `--replies`: the same for the automatic replies, which have to be off and stay so.
//!
//! The last two work without the draft.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, ensure};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};
use rustlook_core::compose::{Draft, DraftAttachment};
use rustlook_core::owa_source::{OwaSource, Writes};
use rustlook_core::source::MailSource;
use rustlook_core::store::{FolderKind, NewFolder, NewMessage, Recipient};

use crate::settings_trial;

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub sign_in_timeout: Duration,
    pub sign_in: bool,
    /// The kinds of writes the owner of the mailbox agreed to try.
    pub writes: Writes,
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
            .filter(|message| message.subject.starts_with(SUBJECT_PREFIX))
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
                .filter(|message| message.subject.starts_with(SUBJECT_PREFIX))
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
                    ..Writes::NONE
                }
                && writes != Writes::NONE,
        "this check works on a draft the tool creates: --drafts is needed"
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
                checks(bridge.clone(), writes).await?;
            }
            let keys = settings_trial::keys(writes.settings, writes.replies);
            if !keys.is_empty() {
                println!("settings: one of each area is changed, then put back.");
                let source = OwaSource::new(bridge.clone()).allowing(writes);
                settings_trial::run(&*bridge, &source, &keys).await?;
            }
            println!("write check passed");
            Ok(())
        }
    }
    .await;
    bridge.shutdown().await?;
    outcome
}

async fn checks(bridge: Arc<LiveBridge>, writes: Writes) -> anyhow::Result<()> {
    let kinds: Vec<&str> = [
        (writes.drafts, "drafts"),
        (writes.marks, "marks"),
        (writes.moves, "moves"),
        (writes.send, "sending to yourself"),
        (writes.attachments, "files"),
    ]
    .iter()
    .filter_map(|(allowed, name)| allowed.then_some(*name))
    .collect();
    println!(
        "write check on the signed-in mailbox: {}. Only a draft made by this check is touched.",
        kinds.join(", ")
    );
    let source = Arc::new(OwaSource::new(bridge).allowing(writes));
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
    draft.body =
        "This message was written by `rustlook-dev write-check`. It can be deleted.".into();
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
        // Sending is not instant: the draft leaves its folder, the message arrives and the
        // copy is filed a moment later, in no fixed order.
        let deadline = tokio::time::Instant::now() + DELIVERY_TIMEOUT;
        let (mut left_drafts, mut received, mut sent) = (false, None, None);
        loop {
            if !left_drafts {
                left_drafts = check
                    .find_subject(FolderKind::Drafts, &subject)
                    .await?
                    .is_none();
            }
            if received.is_none() {
                received = check.find_subject(FolderKind::Inbox, &subject).await?;
            }
            if sent.is_none() {
                sent = check.find_subject(FolderKind::Sent, &subject).await?;
            }
            if left_drafts && received.is_some() && sent.is_some() {
                break;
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
        step("the draft left the Drafts folder");
        let received = received.context("the message arrived")?;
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

        if writes.moves {
            let mut leftovers = vec![received.remote_id];
            leftovers.extend(sent.map(|message| message.remote_id));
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
            step("both copies are deleted: they are in the deleted items");
        } else {
            println!(
                "        left in place: the message in your inbox and its copy in the sent items"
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
    ]
    .iter()
    .filter_map(|(tried, name)| (!tried).then_some(*name))
    .collect();
    if !skipped.is_empty() {
        println!("        not tried: {}", skipped.join(", "));
    }
    Ok(())
}

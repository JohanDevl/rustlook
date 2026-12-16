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
use rustlook_core::source::MailSource;
use rustlook_core::store::{FolderKind, NewMessage, Store};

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

async fn checks(bridge: Arc<LiveBridge>, messages: usize) -> anyhow::Result<usize> {
    println!("read check on the signed-in mailbox (numbers only, nothing is changed)");
    let mut failures = 0;
    let source = Arc::new(OwaSource::new(bridge));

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
            "{} messages; with sender address {}, with date {}, with subject {}, with preview {}, with conversation {}, unread {}, with attachments {}",
            page.messages.len(),
            count(&|message| message.sender.address.contains('@')),
            count(&|message| message.received_at.is_some()),
            count(&|message| !message.subject.is_empty()),
            count(&|message| !message.preview.is_empty()),
            count(&|message| message.conversation_id.is_some()),
            count(&|message| !message.is_read),
            count(&|message| message.has_attachments),
        )
    });
    failures += usize::from(page.is_err());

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

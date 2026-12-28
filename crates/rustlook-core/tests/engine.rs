//! The mail engine against an in-memory mailbox: sync, bodies, optimistic actions and outbox.

use std::sync::Arc;

use rustlook_core::config;
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{EngineError, MailEngine, SyncOptions};
use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
use rustlook_core::source::BodyContent;
use rustlook_store::{
    FolderKind, MessageKind, NewMessage, OutboxState, Recipient, SearchQuery, Standing, Store,
};

/// 2027-01-15T12:00:00Z
const NOW: i64 = 1_800_014_400_000;
const HOUR: i64 = 3_600_000;

struct World {
    source: Arc<DemoSource>,
    store: Arc<Store>,
    engine: MailEngine,
    account: i64,
}

impl World {
    /// A demo mailbox with `filler` extra messages in the inbox, not synced yet.
    async fn new(filler: usize, options: SyncOptions) -> World {
        let source = Arc::new(DemoSource::sample(NOW, filler));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let engine = MailEngine::new(store.clone(), source.clone(), options);
        let account = engine.identify().await.unwrap().id;
        source.clear_calls();
        World {
            source,
            store,
            engine,
            account,
        }
    }

    /// The demo mailbox after a first full sync.
    async fn synced() -> World {
        let world = World::new(0, options(50, 50, 20)).await;
        world.engine.sync(world.account).await.unwrap();
        world.source.clear_calls();
        world
    }

    fn folder(&self, kind: FolderKind) -> rustlook_store::Folder {
        self.store
            .folder_by_kind(self.account, kind)
            .unwrap()
            .unwrap()
    }

    fn message(&self, remote_id: &str) -> rustlook_store::Message {
        self.store
            .message_by_remote_id(self.account, remote_id)
            .unwrap()
            .unwrap_or_else(|| panic!("{remote_id} is not cached"))
    }

    fn id(&self, remote_id: &str) -> i64 {
        self.message(remote_id).id
    }

    fn cached(&self, remote_id: &str) -> bool {
        self.store
            .message_by_remote_id(self.account, remote_id)
            .unwrap()
            .is_some()
    }
}

fn options(inbox: usize, others: usize, page: usize) -> SyncOptions {
    SyncOptions {
        initial_inbox_messages: inbox,
        initial_folder_messages: others,
        page_size: page,
    }
}

fn incoming(remote_id: &str, subject: &str, received_at: i64) -> NewMessage {
    NewMessage {
        remote_id: remote_id.into(),
        sender: Recipient::new("Ada Lovelace", "ada.lovelace@example.com"),
        subject: subject.into(),
        preview: subject.into(),
        received_at: Some(received_at),
        ..NewMessage::default()
    }
}

// ---------------------------------------------------------------------------------------
// Sync
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn the_account_is_recorded_as_signed_in() {
    let world = World::new(0, SyncOptions::default()).await;
    let account = world.store.account(world.account).unwrap().unwrap();
    assert_eq!(account.address, "demo.user@example.com");
    assert_eq!(account.display_name, "Demo User");
    assert_eq!(account.session_state, "signed_in");
}

#[tokio::test]
async fn a_mailbox_that_is_already_there_is_not_added_again() {
    let source = Arc::new(DemoSource::sample(NOW, 0));
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = MailEngine::new(store.clone(), source, SyncOptions::default());
    let others = ["Demo.User@Example.com ".to_owned()];
    let error = engine.identify_beside(&others).await.unwrap_err();
    assert!(matches!(error, EngineError::AlreadyHere(_)), "{error}");
    assert!(store.accounts().unwrap().is_empty(), "nothing is recorded");
    let others = ["somebody.else@example.com".to_owned()];
    engine.identify_beside(&others).await.unwrap();
}

#[tokio::test]
async fn the_cache_of_a_mailbox_is_kept_from_whoever_else_signs_in() {
    let world = World::synced().await;
    world.engine.check_owner(world.account).await.unwrap();
    assert_eq!(
        world.source.calls(),
        ["mailbox"],
        "one call when all is well"
    );

    // Another mailbox answers now, with folders the cache does not know.
    let other = MailEngine::new(
        world.store.clone(),
        Arc::new(DemoSource::second(NOW)),
        SyncOptions::default(),
    );
    let error = other.check_owner(world.account).await.unwrap_err();
    assert!(
        matches!(&error, EngineError::OtherMailbox(address) if address == "demo.user@example.org"),
        "{error}"
    );
    assert!(world.cached("demo-01"));
}

#[tokio::test]
async fn a_mailbox_whose_address_changed_keeps_its_cache() {
    let world = World::synced().await;
    world
        .source
        .set_owner("Demo.Married@example.com", "Demo Married");
    world.engine.check_owner(world.account).await.unwrap();
    let account = world.store.account(world.account).unwrap().unwrap();
    assert_eq!(account.address, "demo.married@example.com");
    assert_eq!(account.display_name, "Demo Married");
    assert!(world.cached("demo-01"));
    assert_eq!(world.store.accounts().unwrap().len(), 1);

    // An address Outlook does not give says nothing: the mailbox stays as it is.
    world.source.set_owner("", "Demo Married");
    world.engine.check_owner(world.account).await.unwrap();
    let account = world.store.account(world.account).unwrap().unwrap();
    assert_eq!(account.address, "demo.married@example.com");
}

#[tokio::test]
async fn the_first_sync_takes_the_folders_then_the_inbox_then_the_rest() {
    let world = World::new(30, options(20, 5, 10)).await;
    let report = world.engine.sync(world.account).await.unwrap();

    let calls = world.source.calls();
    assert_eq!(
        &calls[..3],
        ["folders", "messages inbox 0 10", "messages inbox 10 10"]
    );
    assert!(
        !calls.contains(&"messages inbox 20 10".to_owned()),
        "the first sync stops at the configured number: {calls:?}"
    );
    assert!(
        calls[3..]
            .iter()
            .all(|call| !call.starts_with("messages inbox")),
        "{calls:?}"
    );

    let folders = world.store.folders(world.account).unwrap();
    assert_eq!(folders.len(), 8);
    assert_eq!(folders[0].kind, FolderKind::Inbox);
    assert!(folders.iter().all(|folder| folder.synced_at.is_some()));

    let inbox = world.folder(FolderKind::Inbox);
    assert_eq!(
        (inbox.total_count, inbox.unread_count),
        (37, 8),
        "counters come from the server"
    );
    assert_eq!(
        world.store.count_messages(inbox.id).unwrap(),
        20,
        "only the latest are cached"
    );
    let newest = world.store.messages_in_folder(inbox.id, 1, 0).unwrap();
    assert_eq!(newest[0].remote_id, "demo-01");
    assert_eq!(report.folders_synced, 8);
    assert_eq!(
        report.inserted,
        20 + 5,
        "20 of the inbox and the 5 messages of the other folders"
    );
}

#[tokio::test]
async fn a_sync_without_news_only_looks_at_the_first_page_of_the_inbox() {
    let world = World::synced().await;
    let report = world.engine.sync(world.account).await.unwrap();
    assert_eq!(world.source.calls(), ["folders", "messages inbox 0 20"]);
    assert_eq!(report.folders_synced, 1);
    assert!(!report.changed_anything());
}

#[tokio::test]
async fn new_changed_and_deleted_messages_are_picked_up() {
    let world = World::synced().await;
    world.source.add_message(
        "inbox",
        incoming("new-1", "Fresh news", NOW + HOUR),
        BodyContent::Text("hello".into()),
    );
    world
        .source
        .edit_message("demo-02", |message| message.is_read = true);
    world.source.remove_message("demo-06");

    let report = world.engine.sync_inbox(world.account).await.unwrap();
    assert_eq!((report.inserted, report.updated, report.removed), (1, 1, 1));
    assert_eq!(world.source.calls(), ["folders", "messages inbox 0 20"]);

    let inbox = world.folder(FolderKind::Inbox);
    let first = &world.store.messages_in_folder(inbox.id, 1, 0).unwrap()[0];
    assert_eq!(first.subject, "Fresh news");
    assert!(world.message("demo-02").is_read);
    assert!(!world.cached("demo-06"));
    assert_eq!((inbox.total_count, inbox.unread_count), (7, 2));
}

/// The subjects of the new mail to announce.
fn arrivals(world: &World) -> Vec<String> {
    let arrived = world.engine.take_arrivals().unwrap();
    arrived.into_iter().map(|message| message.subject).collect()
}

#[tokio::test]
async fn new_mail_is_told_once_and_the_first_sync_brings_none() {
    let world = World::synced().await;
    assert!(arrivals(&world).is_empty(), "a mailbox is not news");

    let text = || BodyContent::Text(String::new());
    // The server may list a message a little after a newer one.
    for (id, subject, at) in [
        ("new-1", "Older", NOW + HOUR),
        ("new-2", "Newer", NOW + HOUR + 1),
    ] {
        world
            .source
            .add_message("inbox", incoming(id, subject, at), text());
    }
    world.engine.sync(world.account).await.unwrap();
    assert_eq!(arrivals(&world), ["Newer", "Older"]);
    assert!(arrivals(&world).is_empty());

    world.source.add_message(
        "inbox",
        incoming("late", "Late", NOW + HOUR - 60_000),
        text(),
    );
    world.engine.sync(world.account).await.unwrap();
    assert_eq!(arrivals(&world), ["Late"]);
}

#[tokio::test]
async fn what_is_not_new_mail_is_not_told() {
    let world = World::synced().await;
    let text = || BodyContent::Text(String::new());
    // Read on another device already, put back in the inbox from a folder the cache does not
    // have it from, and new in another folder.
    let read = NewMessage {
        is_read: true,
        ..incoming("read", "Read elsewhere", NOW + HOUR)
    };
    world.source.add_message("inbox", read, text());
    let old = incoming("old", "Put back", NOW - 1000 * HOUR);
    world.source.add_message("inbox", old, text());
    let sorted = incoming("sorted", "Sorted by a rule", NOW + HOUR);
    world.source.add_message("projects", sorted, text());
    world.engine.sync(world.account).await.unwrap();
    assert!(world.cached("read") && world.cached("old") && world.cached("sorted"));
    assert!(arrivals(&world).is_empty());

    // The cache has this one in another folder: it was moved, not received.
    world.source.relocate_message("sorted", "inbox");
    world.engine.sync(world.account).await.unwrap();
    assert!(arrivals(&world).is_empty());

    // Read before anybody asked.
    let quick = incoming("quick", "Quick", NOW + 2 * HOUR);
    world.source.add_message("inbox", quick, text());
    world.engine.sync(world.account).await.unwrap();
    let quick = world.id("quick");
    world.engine.mark_read(&[quick], true).unwrap();
    assert!(arrivals(&world).is_empty());
}

#[tokio::test]
async fn new_mail_is_told_when_the_sync_fails_after_the_inbox() {
    let world = World::synced().await;
    world.source.add_message(
        "inbox",
        incoming("new-1", "Fresh news", NOW + HOUR),
        BodyContent::Text(String::new()),
    );
    let archived = incoming("filed", "Filed", NOW + HOUR);
    world
        .source
        .add_message("archive", archived, BodyContent::Text(String::new()));
    world.source.fail_messages_of(Some("archive"));
    assert!(world.engine.sync(world.account).await.is_err());
    assert_eq!(arrivals(&world), ["Fresh news"]);

    world.source.fail_messages_of(None);
    world.engine.sync(world.account).await.unwrap();
    assert!(arrivals(&world).is_empty(), "it was told already");
}

#[tokio::test]
async fn mail_that_comes_to_an_emptied_inbox_is_told() {
    let world = World::synced().await;
    for id in world.source.server_folder("inbox") {
        world.source.remove_message(&id);
    }
    world.engine.sync(world.account).await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    world.source.add_message(
        "inbox",
        incoming("new-1", "Fresh news", now.as_millis() as i64),
        BodyContent::Text(String::new()),
    );
    world.engine.sync(world.account).await.unwrap();
    assert_eq!(arrivals(&world), ["Fresh news"]);
}

#[tokio::test]
async fn opening_a_message_learns_whether_its_sender_is_a_colleague_and_a_sync_keeps_it() {
    let world = World::synced().await;
    let id = world.id("demo-02");
    world.source.set_sender_internal("demo-02", true);
    world.engine.body(id).await.unwrap();
    assert!(world.message("demo-02").sender_internal);

    // Outlook Web's list calls every sender an outside address: that does not undo what the
    // message said.
    world.source.set_sender_internal("demo-02", false);
    world
        .source
        .edit_message("demo-02", |message| message.is_read = true);
    world.engine.sync_inbox(world.account).await.unwrap();
    assert!(world.message("demo-02").is_read, "the sync went through");
    assert!(world.message("demo-02").sender_internal);

    // The body is cached with what it said: opening it again asks nothing.
    world.source.clear_calls();
    world.engine.body(id).await.unwrap();
    assert!(
        world.source.calls().is_empty(),
        "{:?}",
        world.source.calls()
    );
}

#[tokio::test]
async fn an_incremental_sync_pages_until_nothing_is_new() {
    let world = World::new(40, options(50, 50, 10)).await;
    world.engine.sync(world.account).await.unwrap();
    // Twelve new messages: more than a page.
    for index in 0..12 {
        world.source.add_message(
            "inbox",
            incoming(&format!("burst-{index:02}"), "Burst", NOW + HOUR + index),
            BodyContent::Text(String::new()),
        );
    }
    world.source.clear_calls();
    let report = world.engine.sync_inbox(world.account).await.unwrap();
    assert_eq!(report.inserted, 12);
    assert_eq!(
        world.source.calls(),
        [
            "folders",
            "messages inbox 0 10",
            "messages inbox 10 10",
            "messages inbox 20 10"
        ],
        "two pages with news, then one without ends the sync"
    );
    assert_eq!(
        report.removed, 0,
        "what lies beyond the pages read is left alone"
    );
    assert_eq!(
        world
            .store
            .count_messages(world.folder(FolderKind::Inbox).id)
            .unwrap(),
        59
    );
}

#[tokio::test]
async fn a_message_moved_on_the_server_follows_and_only_touched_folders_are_read() {
    let world = World::synced().await;
    world.source.relocate_message("demo-05", "archive");
    let report = world.engine.sync(world.account).await.unwrap();
    assert_eq!(
        world.source.calls(),
        ["folders", "messages inbox 0 20", "messages archive 0 20"],
        "only the inbox and the folder whose counters moved"
    );
    assert_eq!(
        world.message("demo-05").folder_id,
        world.folder(FolderKind::Archive).id
    );
    assert_eq!(report.folders_synced, 2);
}

#[tokio::test]
async fn messages_sharing_the_oldest_timestamp_of_a_page_are_not_taken_for_deleted() {
    let world = World::new(0, options(50, 50, 4)).await;
    // Six more messages with the very same date, older than the seven of the sample.
    for index in 0..6 {
        world.source.add_message(
            "inbox",
            incoming(&format!("twin-{index}"), "Twin", NOW - 1000 * HOUR),
            BodyContent::Text(String::new()),
        );
    }
    world.engine.sync(world.account).await.unwrap();
    let inbox = world.folder(FolderKind::Inbox).id;
    assert_eq!(world.store.count_messages(inbox).unwrap(), 13);
    // The first page of the next syncs ends in the middle of nothing special; the pages
    // after it are not read. Nothing may disappear.
    world
        .source
        .edit_message("demo-01", |message| message.is_read = true);
    world.engine.sync_inbox(world.account).await.unwrap();
    world.engine.sync_inbox(world.account).await.unwrap();
    assert_eq!(world.store.count_messages(inbox).unwrap(), 13);
}

#[tokio::test]
async fn a_failing_server_leaves_the_cache_as_it_was() {
    let world = World::synced().await;
    world.source.set_offline(true);
    let error = world.engine.sync(world.account).await.unwrap_err();
    assert!(
        matches!(error, EngineError::Source(ref source) if source.is_transient()),
        "{error}"
    );
    assert_eq!(world.store.folders(world.account).unwrap().len(), 8);
    assert!(world.cached("demo-01"));

    world.source.set_offline(false);
    world.source.set_signed_out(true);
    let error = world.engine.sync(world.account).await.unwrap_err();
    assert!(
        matches!(
            error,
            EngineError::Source(rustlook_core::source::SourceError::SignInRequired)
        ),
        "{error}"
    );
}

// ---------------------------------------------------------------------------------------
// Bodies
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn a_body_is_fetched_once_sanitized_and_made_searchable() {
    let world = World::synced().await;
    let junk = world.id("demo-11");
    assert!(!world.message("demo-11").has_body);

    let body = world.engine.body(junk).await.unwrap();
    assert!(
        !body.html.contains("script") && !body.html.contains("steal"),
        "{}",
        body.html
    );
    assert!(body.text.contains("to claim your prize"), "{}", body.text);
    assert!(world.message("demo-11").has_body);

    let again = world.engine.body(junk).await.unwrap();
    assert_eq!(again, body);
    assert_eq!(
        world.source.calls(),
        ["body demo-11"],
        "the second read comes from the cache"
    );

    let hits = world
        .store
        .search(
            world.account,
            None,
            &SearchQuery::parse("claim prize", 0),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn a_plain_text_body_is_cached_as_html_and_attachments_are_listed() {
    let world = World::synced().await;
    let plain = world.engine.body(world.id("demo-12")).await.unwrap();
    assert!(
        plain
            .html
            .contains("<blockquote><p>Do we keep line breaks?<br>And quotes?</p></blockquote>"),
        "{}",
        plain.html
    );
    assert!(
        plain
            .html
            .contains("<a href=\"https://example.com/plain-text\">"),
        "{}",
        plain.html
    );

    let with_file = world.id("demo-02");
    world.engine.body(with_file).await.unwrap();
    let attachments = world.store.attachments(with_file).unwrap();
    assert_eq!(attachments.len(), 2);
    assert_eq!(attachments[0].name, "settings.png");
    assert!(!attachments[0].is_inline);
    // The picture shown in the text is listed too, with the id the text names it by.
    assert!(attachments[1].is_inline);
    assert_eq!(
        attachments[1].content_id.as_deref(),
        Some("toggle@demo.example")
    );
}

#[tokio::test]
async fn neighbours_are_prefetched_until_something_fails() {
    let world = World::synced().await;
    let ids = [
        world.id("demo-01"),
        world.id("demo-02"),
        world.id("demo-03"),
    ];
    world.engine.body(ids[1]).await.unwrap();
    world.source.clear_calls();
    assert_eq!(world.engine.prefetch_bodies(&ids).await, 2);
    assert_eq!(world.source.calls(), ["body demo-01", "body demo-03"]);

    world.source.set_offline(true);
    assert_eq!(
        world
            .engine
            .prefetch_bodies(&[world.id("demo-04"), world.id("demo-05")])
            .await,
        0
    );
    let error = world.engine.body(world.id("demo-04")).await.unwrap_err();
    assert!(matches!(error, EngineError::Source(_)), "{error}");
    assert!(matches!(
        world.engine.body(424_242).await.unwrap_err(),
        EngineError::UnknownMessage(424_242)
    ));
}

#[tokio::test]
async fn old_bodies_are_purged_by_the_retention_setting() {
    let world = World::synced().await;
    let old = world.id("demo-10");
    let recent = world.id("demo-01");
    world.engine.body(old).await.unwrap();
    world.engine.body(recent).await.unwrap();

    let keep = |months| config::Sync {
        body_retention_months: months,
        ..config::Sync::default()
    };
    assert_eq!(
        world.engine.purge_old_bodies(&keep(0), NOW).unwrap(),
        0,
        "0 keeps everything"
    );
    assert_eq!(world.engine.purge_old_bodies(&keep(1), NOW).unwrap(), 1);
    assert!(!world.message("demo-10").has_body);
    assert!(world.message("demo-01").has_body);
}

// ---------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn an_action_shows_at_once_and_reaches_the_server_on_flush() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    assert_eq!(world.engine.mark_read(&[id], true).unwrap(), 1);

    assert!(
        world.message("demo-01").is_read,
        "the cache changes before any call"
    );
    assert_eq!(world.folder(FolderKind::Inbox).unread_count, 1);
    assert!(world.source.calls().is_empty());
    assert!(!world.source.server_message("demo-01").unwrap().1.is_read);
    assert_eq!(world.store.pending_outbox_count(world.account).unwrap(), 1);

    let report = world.engine.flush_outbox(world.account).await.unwrap();
    assert_eq!((report.sent, report.failed, report.waiting), (1, 0, 0));
    assert!(world.source.server_message("demo-01").unwrap().1.is_read);
    assert_eq!(world.source.calls(), ["set_read demo-01 true"]);

    assert_eq!(
        world.engine.mark_read(&[id], true).unwrap(),
        0,
        "nothing to do, nothing queued"
    );
    assert_eq!(world.store.pending_outbox_count(world.account).unwrap(), 0);
}

#[tokio::test]
async fn flag_archive_move_and_delete_all_go_through_the_outbox() {
    let world = World::synced().await;
    let (first, second, third) = (
        world.id("demo-01"),
        world.id("demo-04"),
        world.id("demo-05"),
    );
    let projects = world
        .store
        .folder_by_remote_id(world.account, "projects")
        .unwrap()
        .unwrap();

    assert_eq!(
        world.engine.set_flagged(&[first, second], true).unwrap(),
        1,
        "demo-01 was flagged already"
    );
    assert_eq!(world.engine.archive(&[first]).unwrap(), 1);
    assert_eq!(world.engine.move_to(&[second], projects.id).unwrap(), 1);
    assert_eq!(world.engine.delete(&[third]).unwrap(), 1);
    assert_eq!(
        world.message("demo-01").folder_id,
        world.folder(FolderKind::Archive).id
    );
    assert_eq!(
        world.message("demo-05").folder_id,
        world.folder(FolderKind::Deleted).id
    );

    let report = world.engine.flush_outbox(world.account).await.unwrap();
    assert_eq!((report.sent, report.waiting), (4, 0));
    assert_eq!(
        world.source.calls(),
        [
            "set_flagged demo-04 true",
            "move demo-01 archive",
            "move demo-04 projects",
            "move demo-05 deleted"
        ]
    );
    assert!(world.source.server_message("demo-04").unwrap().1.is_flagged);
    assert_eq!(world.source.server_message("demo-05").unwrap().0, "deleted");

    // Deleting from the deleted items is for good.
    assert_eq!(world.engine.delete(&[third]).unwrap(), 1);
    assert!(!world.cached("demo-05"));
    world.engine.flush_outbox(world.account).await.unwrap();
    assert!(world.source.server_message("demo-05").is_none());

    // The server and the cache agree: the next sync changes nothing.
    let report = world.engine.sync(world.account).await.unwrap();
    assert_eq!(report.removed, 0);
    assert_eq!(world.message("demo-04").folder_id, projects.id);
}

#[tokio::test]
async fn offline_actions_wait_in_order_and_go_out_later() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    world.source.set_offline(true);
    world.engine.mark_read(&[id], true).unwrap();
    world.engine.archive(&[id]).unwrap();

    let report = world
        .engine
        .flush_outbox_at(world.account, NOW)
        .await
        .unwrap();
    assert_eq!((report.sent, report.failed, report.waiting), (0, 0, 2));
    assert_eq!(
        world.source.calls(),
        ["set_read demo-01 true"],
        "the second waits behind the first"
    );
    assert!(
        world.message("demo-01").is_read,
        "the cache keeps the user's intent"
    );

    // Too early for the retry: nothing is even tried.
    world.source.set_offline(false);
    world.source.clear_calls();
    let report = world
        .engine
        .flush_outbox_at(world.account, NOW + 1_000)
        .await
        .unwrap();
    assert_eq!(report.waiting, 2);
    assert!(world.source.calls().is_empty());

    let report = world
        .engine
        .flush_outbox_at(world.account, NOW + 60_000)
        .await
        .unwrap();
    assert_eq!((report.sent, report.waiting), (2, 0));
    assert_eq!(
        world.source.calls(),
        ["set_read demo-01 true", "move demo-01 archive"]
    );
}

#[tokio::test]
async fn an_expired_session_keeps_the_actions_for_after_the_sign_in() {
    let world = World::synced().await;
    world.source.set_signed_out(true);
    world
        .engine
        .set_flagged(&[world.id("demo-02")], true)
        .unwrap();
    let report = world
        .engine
        .flush_outbox_at(world.account, NOW)
        .await
        .unwrap();
    assert_eq!(report.waiting, 1);

    // A sync must not run over the pending action and bring the old state back.
    let error = world.engine.sync(world.account).await.unwrap_err();
    assert!(matches!(error, EngineError::ActionsPending(1)), "{error}");
    assert!(world.message("demo-02").is_flagged);

    world.source.set_signed_out(false);
    let report = world
        .engine
        .flush_outbox_at(world.account, NOW)
        .await
        .unwrap();
    assert_eq!(
        (report.sent, report.waiting),
        (1, 0),
        "no backoff after a sign-in"
    );
    assert!(world.source.server_message("demo-02").unwrap().1.is_flagged);
}

#[tokio::test]
async fn a_refused_action_is_undone_explained_and_does_not_block_the_next() {
    let world = World::synced().await;
    let (first, second) = (world.id("demo-01"), world.id("demo-02"));
    let inbox = world.folder(FolderKind::Inbox);
    world.engine.archive(&[first]).unwrap();
    world.engine.mark_read(&[second], true).unwrap();
    assert_eq!(
        world.folder(FolderKind::Inbox).total_count,
        inbox.total_count - 1
    );

    world.source.refuse_next("the archive is full");
    let report = world.engine.flush_outbox(world.account).await.unwrap();
    assert_eq!((report.sent, report.failed, report.waiting), (1, 1, 0));

    // The message is back in the inbox, counters included; the later action went through.
    assert_eq!(world.message("demo-01").folder_id, inbox.id);
    let restored = world.folder(FolderKind::Inbox);
    assert_eq!(restored.total_count, inbox.total_count);
    assert_eq!(restored.unread_count, inbox.unread_count - 1);
    assert!(world.source.server_message("demo-02").unwrap().1.is_read);

    let failed = world.engine.failed_actions(world.account).unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].kind, "move");
    assert_eq!(failed[0].state, OutboxState::Failed);
    assert!(
        failed[0]
            .last_error
            .as_deref()
            .unwrap()
            .contains("the archive is full")
    );
    world.engine.dismiss_failed_action(failed[0].id).unwrap();
    assert!(
        world
            .engine
            .failed_actions(world.account)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_refused_read_or_flag_change_is_undone_too() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    world.engine.mark_read(&[id], true).unwrap();
    world.source.refuse_next("no");
    world.engine.flush_outbox(world.account).await.unwrap();
    assert!(!world.message("demo-01").is_read);
    assert_eq!(world.folder(FolderKind::Inbox).unread_count, 2);

    world.engine.set_flagged(&[id], false).unwrap();
    world.source.refuse_next("no");
    world.engine.flush_outbox(world.account).await.unwrap();
    assert!(world.message("demo-01").is_flagged);
}

#[tokio::test]
async fn a_new_id_after_a_move_is_used_by_the_actions_queued_behind_it() {
    let world = World::synced().await;
    world.source.set_new_ids_on_move(true);
    let id = world.id("demo-02");
    world.engine.archive(&[id]).unwrap();
    world.engine.mark_read(&[id], true).unwrap();
    let report = world.engine.flush_outbox(world.account).await.unwrap();
    assert_eq!(report.sent, 2);

    let moved = world.store.message(id).unwrap().unwrap();
    assert_ne!(moved.remote_id, "demo-02");
    let (folder, header) = world.source.server_message(&moved.remote_id).unwrap();
    assert_eq!(folder, "archive");
    assert!(header.is_read, "the read flag went to the new id");
}

#[tokio::test]
async fn actions_on_nothing_or_without_the_needed_folder_are_clear() {
    let world = World::synced().await;
    assert_eq!(world.engine.mark_read(&[], true).unwrap(), 0);
    assert_eq!(world.engine.mark_read(&[987_654], true).unwrap(), 0);
    assert!(matches!(
        world
            .engine
            .move_to(&[world.id("demo-01")], 987_654)
            .unwrap_err(),
        EngineError::UnknownFolder(987_654)
    ));

    let bare = Arc::new(DemoSource::empty("me@example.com", "Me"));
    bare.add_folder("inbox", "Inbox", FolderKind::Inbox, None);
    bare.add_message(
        "inbox",
        incoming("m1", "Hello", NOW),
        BodyContent::Text("hi".into()),
    );
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = MailEngine::new(store.clone(), bare, SyncOptions::default());
    let account = engine.identify().await.unwrap().id;
    engine.sync(account).await.unwrap();
    let id = store
        .message_by_remote_id(account, "m1")
        .unwrap()
        .unwrap()
        .id;
    assert!(matches!(
        engine.archive(&[id]).unwrap_err(),
        EngineError::NoSuchFolder("archive")
    ));
    assert!(matches!(
        engine.delete(&[id]).unwrap_err(),
        EngineError::NoSuchFolder("deleted items")
    ));
    assert_eq!(store.pending_outbox_count(account).unwrap(), 0);
}

#[tokio::test]
async fn a_folder_removed_on_the_server_disappears_with_its_messages() {
    let source = Arc::new(DemoSource::empty("me@example.com", "Me"));
    source.add_folder("inbox", "Inbox", FolderKind::Inbox, None);
    source.add_folder("temp", "Temp", FolderKind::Custom, None);
    source.add_message(
        "temp",
        incoming("t1", "Temporary", NOW),
        BodyContent::Text(String::new()),
    );
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = MailEngine::new(store.clone(), source.clone(), SyncOptions::default());
    let account = engine.identify().await.unwrap().id;
    engine.sync(account).await.unwrap();
    assert!(store.message_by_remote_id(account, "t1").unwrap().is_some());

    let rebuilt = Arc::new(DemoSource::empty("me@example.com", "Me"));
    rebuilt.add_folder("inbox", "Inbox", FolderKind::Inbox, None);
    let engine = MailEngine::new(store.clone(), rebuilt, SyncOptions::default());
    engine.sync(account).await.unwrap();
    assert_eq!(store.folders(account).unwrap().len(), 1);
    assert!(store.message_by_remote_id(account, "t1").unwrap().is_none());
}

// ---------------------------------------------------------------------------------------
// Drafts and sending
// ---------------------------------------------------------------------------------------

use rustlook_core::compose::{ComposeKind, Draft, Original, Problem, QuoteLabels};

fn new_draft(to: &str, subject: &str, body: &str) -> Draft {
    Draft {
        to: vec![Recipient::new("", to)],
        subject: subject.into(),
        body: body.into(),
        ..Draft::new()
    }
}

fn writes(world: &World) -> Vec<String> {
    world
        .source
        .calls()
        .into_iter()
        .filter(|call| !call.starts_with("find_people"))
        .collect()
}

#[tokio::test]
async fn a_draft_is_saved_on_the_server_and_mirrored_in_the_cache() {
    let world = World::synced().await;
    let drafts_before = world.source.server_folder("drafts").len();
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Some **bold** text");
    let id = world
        .engine
        .save_draft(world.account, &mut draft)
        .await
        .unwrap();

    let remote_id = draft.remote_id.clone().expect("the server gave an id");
    assert!(draft.change_key.is_some());
    let cached = world.store.message(id).unwrap().unwrap();
    assert_eq!(cached.remote_id, remote_id);
    assert_eq!(cached.folder_id, world.folder(FolderKind::Drafts).id);
    assert!(cached.is_draft && cached.is_read);
    assert_eq!(cached.subject, "Hello");
    assert_eq!(cached.preview, "Some bold text");
    assert_eq!(cached.sender.address, "demo.user@example.com");
    assert_eq!(cached.to[0].address, "ada.lovelace@example.com");
    let body = world.store.body(id).unwrap().unwrap();
    assert_eq!(body.html, "<p>Some <strong>bold</strong> text</p>");

    let (folder, on_server) = world.source.server_message(&remote_id).unwrap();
    assert_eq!(folder, "drafts");
    assert!(on_server.is_draft);
    assert_eq!(
        world.source.server_body(&remote_id),
        Some(BodyContent::Html(
            "<p>Some <strong>bold</strong> text</p>".into()
        ))
    );

    // Saving again updates the same draft: no second one appears.
    draft.body.push_str("\n\nMore.");
    let again = world
        .engine
        .save_draft(world.account, &mut draft)
        .await
        .unwrap();
    assert_eq!(again, id);
    assert_eq!(draft.remote_id.as_deref(), Some(remote_id.as_str()));
    assert_eq!(
        world.source.server_folder("drafts").len(),
        drafts_before + 1
    );
    assert!(
        world
            .store
            .body(id)
            .unwrap()
            .unwrap()
            .html
            .contains("More.")
    );
    assert_eq!(
        writes(&world),
        ["save_draft new", &format!("save_draft {remote_id}")]
    );

    // The sync that follows agrees with what the cache already shows.
    let report = world.engine.sync(world.account).await.unwrap();
    assert_eq!(world.store.message(id).unwrap().unwrap().subject, "Hello");
    assert!(
        world.store.body(id).unwrap().is_some(),
        "the body is kept: {report:?}"
    );
}

#[tokio::test]
async fn sending_saves_then_sends_and_the_mail_moves_to_the_sent_items() {
    let world = World::synced().await;
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi Ada");
    world
        .engine
        .send_draft(world.account, &mut draft)
        .await
        .unwrap();
    let remote_id = draft.remote_id.clone().unwrap();
    assert_eq!(
        writes(&world),
        [
            "save_draft new".to_owned(),
            format!("send_draft {remote_id}")
        ]
    );
    assert!(!world.cached(&remote_id), "it left the drafts at once");
    let (folder, sent) = world.source.server_message(&remote_id).unwrap();
    assert_eq!(folder, "sent");
    assert!(!sent.is_draft && sent.sent_at.is_some());

    world.engine.sync(world.account).await.unwrap();
    let cached = world.message(&remote_id);
    assert_eq!(cached.folder_id, world.folder(FolderKind::Sent).id);
    assert!(!cached.is_draft);
}

#[tokio::test]
async fn mail_sent_to_oneself_comes_back_in_the_inbox() {
    let world = World::synced().await;
    let mut draft = new_draft("Demo.User@example.com", "Note to self", "Remember the milk");
    world
        .engine
        .send_draft(world.account, &mut draft)
        .await
        .unwrap();
    world.engine.sync(world.account).await.unwrap();
    let received = world.message(&format!("{}-received", draft.remote_id.unwrap()));
    assert_eq!(received.folder_id, world.folder(FolderKind::Inbox).id);
    assert!(!received.is_read);
    assert_eq!(received.subject, "Note to self");
}

#[tokio::test]
async fn a_message_that_cannot_be_sent_never_reaches_the_server() {
    let world = World::synced().await;
    let mut nobody = Draft::new();
    nobody.subject = "Hello".into();
    nobody.body = "Hi".into();
    let error = world
        .engine
        .send_draft(world.account, &mut nobody)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::NotSendable(problems) if problems == &[Problem::NoRecipient]),
        "{error:?}"
    );
    let mut wrong = new_draft("not an address", "Hello", "Hi");
    let error = world
        .engine
        .send_draft(world.account, &mut wrong)
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::NotSendable(_)), "{error:?}");
    assert!(writes(&world).is_empty(), "{:?}", world.source.calls());

    // An empty subject only deserves a look: it does not block.
    let mut bare = new_draft("ada.lovelace@example.com", "", "Hi");
    world
        .engine
        .send_draft(world.account, &mut bare)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_send_that_fails_keeps_the_draft() {
    let world = World::synced().await;
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi Ada");
    world
        .engine
        .save_draft(world.account, &mut draft)
        .await
        .unwrap();
    let remote_id = draft.remote_id.clone().unwrap();

    world.source.set_offline(true);
    let error = world
        .engine
        .send_draft(world.account, &mut draft)
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::Source(_)), "{error:?}");
    world.source.set_offline(false);
    assert!(world.cached(&remote_id), "the draft is still there");
    assert_eq!(world.source.server_message(&remote_id).unwrap().0, "drafts");

    // And it is never sent twice by itself: sending is the user's call, made again.
    world.source.clear_calls();
    world.engine.sync(world.account).await.unwrap();
    assert!(
        !world
            .source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );
    world
        .engine
        .send_draft(world.account, &mut draft)
        .await
        .unwrap();
    assert_eq!(world.source.server_message(&remote_id).unwrap().0, "sent");
}

#[tokio::test]
async fn a_discarded_draft_is_gone_everywhere() {
    let world = World::synced().await;
    // Nothing saved yet: nothing to ask of the server.
    world
        .engine
        .discard_draft(world.account, &Draft::new())
        .await
        .unwrap();
    assert!(writes(&world).is_empty());

    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi");
    world
        .engine
        .save_draft(world.account, &mut draft)
        .await
        .unwrap();
    let remote_id = draft.remote_id.clone().unwrap();
    world
        .engine
        .discard_draft(world.account, &draft)
        .await
        .unwrap();
    assert!(!world.cached(&remote_id));
    assert!(world.source.server_message(&remote_id).is_none());
}

#[tokio::test]
async fn a_draft_opened_again_is_edited_as_it_was_typed() {
    let world = World::synced().await;
    let mut draft = new_draft("ada.lovelace@example.com", "Plan", "- one\n- **two**");
    draft.cc = vec![Recipient::new("Alan Turing", "alan.turing@example.com")];
    let id = world
        .engine
        .save_draft(world.account, &mut draft)
        .await
        .unwrap();

    let opened = world.engine.open_draft(id).await.unwrap();
    assert_eq!(
        opened, draft,
        "Markdown, recipients and server id all come back"
    );

    // Edited on another device since: what the server has wins, as plain text.
    let remote_id = draft.remote_id.clone().unwrap();
    world
        .source
        .edit_message(&remote_id, |header| header.subject = "Plan v2".into());
    world.engine.sync(world.account).await.unwrap();
    let opened = world.engine.open_draft(world.id(&remote_id)).await.unwrap();
    assert_eq!(opened.subject, "Plan v2");
    assert_eq!(opened.remote_id.as_deref(), Some(remote_id.as_str()));
    assert_eq!(opened.to[0].address, "ada.lovelace@example.com");
    assert!(
        opened.body.contains("one") && !opened.body.contains("**"),
        "{}",
        opened.body
    );

    let not_a_draft = world
        .engine
        .open_draft(world.id("demo-01"))
        .await
        .unwrap_err();
    assert!(
        matches!(not_a_draft, EngineError::NotADraft(_)),
        "{not_a_draft:?}"
    );
}

#[tokio::test]
async fn a_reply_is_written_from_the_cache_and_sent_like_any_message() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    let body = world.engine.body(id).await.unwrap();
    let message = world.store.message(id).unwrap().unwrap();
    let labels = QuoteLabels::default();
    let original = Original {
        message: &message,
        html: &body.html,
        date: "today",
        labels: &labels,
    };
    let mut reply = Draft::reply(&original, "demo.user@example.com", true);
    assert_eq!(reply.kind, ComposeKind::ReplyAll);
    assert_eq!(reply.to[0].address, message.sender.address);
    assert!(reply.subject.to_lowercase().starts_with("re:"));
    reply.body = "Thanks, on it.".into();
    world
        .engine
        .send_draft(world.account, &mut reply)
        .await
        .unwrap();

    let sent = world
        .source
        .server_body(reply.remote_id.as_deref().unwrap())
        .unwrap();
    let BodyContent::Html(html) = sent else {
        panic!("a reply is HTML")
    };
    assert!(html.starts_with("<p>Thanks, on it.</p><hr>"), "{html}");
    assert!(html.contains("<blockquote>"), "{html}");
}

#[tokio::test]
async fn a_forward_keeps_the_files_of_its_original_through_edits_and_reopening() {
    let world = World::synced().await;
    let id = world.id("demo-02");
    let body = world.engine.body(id).await.unwrap();
    let message = world.store.message(id).unwrap().unwrap();
    let labels = QuoteLabels::default();
    let mut forward = Draft::forward(&Original {
        message: &message,
        html: &body.html,
        date: "today",
        labels: &labels,
    });
    forward.body = "For you.".into();
    let names = |draft: &Draft| -> Vec<String> {
        draft.carried.iter().map(|file| file.name.clone()).collect()
    };
    let saved = world
        .engine
        .save_draft(world.account, &mut forward)
        .await
        .unwrap();
    assert_eq!(names(&forward), ["settings.png"]);
    assert!(world.store.message(saved).unwrap().unwrap().has_attachments);

    forward.body.push_str(" And more.");
    world
        .engine
        .save_draft(world.account, &mut forward)
        .await
        .unwrap();
    assert_eq!(names(&forward), ["settings.png"], "an edit changes nothing");
    let reopened = world.engine.open_draft(saved).await.unwrap();
    assert_eq!(names(&reopened), ["settings.png"]);
}

#[tokio::test]
async fn nothing_is_written_or_sent_from_a_read_only_mailbox() {
    let world = World::synced().await;
    let engine = MailEngine::new(
        world.store.clone(),
        world.source.clone(),
        options(50, 50, 20),
    )
    .read_only();
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi");
    for refused in [
        engine
            .save_draft(world.account, &mut draft)
            .await
            .map(|_| ()),
        engine.send_draft(world.account, &mut draft).await,
    ] {
        assert!(matches!(refused, Err(EngineError::ReadOnly)), "{refused:?}");
    }
    draft.remote_id = Some("draft-x".into());
    let refused = engine.discard_draft(world.account, &draft).await;
    assert!(matches!(refused, Err(EngineError::ReadOnly)), "{refused:?}");
    assert!(writes(&world).is_empty());
}

#[tokio::test]
async fn people_come_from_the_cache_first_then_from_the_directory() {
    let world = World::synced().await;
    // Someone who wrote: found without asking the server for more than it must.
    let known = world
        .engine
        .find_people(world.account, "ada", 5)
        .await
        .unwrap();
    assert_eq!(known[0].address, "ada.lovelace@example.com");

    // Someone who never wrote is only in the directory.
    let found = world
        .engine
        .find_people(world.account, "doro", 5)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Dorothy Vaughan");

    // Offline, the cache still completes.
    world.source.set_offline(true);
    let offline = world
        .engine
        .find_people(world.account, "ada", 5)
        .await
        .unwrap();
    assert_eq!(offline[0].address, "ada.lovelace@example.com");
    assert!(
        world
            .engine
            .find_people(world.account, "doro", 5)
            .await
            .unwrap()
            .is_empty()
    );
}

// ---------------------------------------------------------------------------------------
// Server search
// ---------------------------------------------------------------------------------------

fn local_search(world: &World, text: &str) -> Vec<String> {
    world
        .store
        .search(world.account, None, &SearchQuery::parse(text, 0), 100)
        .unwrap()
        .into_iter()
        .map(|hit| hit.message.remote_id)
        .collect()
}

#[tokio::test]
async fn the_server_finds_what_the_cache_never_synced_and_results_merge_without_doubles() {
    // Only the ten newest messages of the inbox are synced; the mailbox has many more.
    let world = World::new(60, options(10, 10, 10)).await;
    world.engine.sync(world.account).await.unwrap();
    let old = NewMessage {
        remote_id: "old-contract".into(),
        subject: "Contrat de maintenance signé".into(),
        sender: Recipient::new("Hélène Dupont", "helene@example.org"),
        preview: "Le contrat est signé.".into(),
        received_at: Some(NOW - 900 * 24 * HOUR),
        is_read: true,
        ..NewMessage::default()
    };
    world.source.add_message(
        "inbox",
        old,
        BodyContent::Text("Le contrat est signé.".into()),
    );
    assert!(
        local_search(&world, "contrat").is_empty(),
        "too old to be in the cache"
    );

    let added = world
        .engine
        .search_server(world.account, "contrat", 25)
        .await
        .unwrap();
    assert_eq!(added, 1);
    assert_eq!(local_search(&world, "contrat"), ["old-contract"]);
    assert_eq!(
        local_search(&world, "from:helene signe"),
        ["old-contract"],
        "operators work on it"
    );
    let cached = world.message("old-contract");
    assert_eq!(cached.folder_id, world.folder(FolderKind::Inbox).id);

    // Asking again adds nothing: each message is there once.
    assert_eq!(
        world
            .engine
            .search_server(world.account, "contrat", 25)
            .await
            .unwrap(),
        0
    );
    assert_eq!(local_search(&world, "contrat").len(), 1);

    // The next sync leaves it alone: it is older than what the sync looks at.
    world.engine.sync(world.account).await.unwrap();
    assert!(world.cached("old-contract"));
    // And it opens like any other message.
    let body = world.engine.body(cached.id).await.unwrap();
    assert!(body.text.contains("signé"));
}

#[tokio::test]
async fn a_server_result_never_overwrites_a_local_change_that_is_waiting() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    assert!(!world.message("demo-01").is_read);
    world.source.set_offline(true);
    world.engine.mark_read(&[id], true).unwrap();
    world.source.set_offline(false);
    // The server still says unread; the cache keeps the user's change.
    let subject = world.message("demo-01").subject;
    let word = subject.split_whitespace().next().unwrap();
    let added = world
        .engine
        .search_server(world.account, word, 25)
        .await
        .unwrap();
    assert_eq!(added, 0);
    assert!(world.message("demo-01").is_read);
}

#[tokio::test]
async fn an_empty_search_asks_nothing_and_a_failure_is_reported() {
    let world = World::synced().await;
    assert_eq!(
        world
            .engine
            .search_server(world.account, "  ", 25)
            .await
            .unwrap(),
        0
    );
    assert!(world.source.calls().is_empty());
    world.source.set_offline(true);
    let error = world
        .engine
        .search_server(world.account, "plan", 25)
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::Source(_)), "{error:?}");
}

// ---------------------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn an_attachment_is_downloaded_once_and_kept_as_a_file() {
    let world = World::synced().await;
    let folder = tempfile::tempdir().unwrap();
    let engine = world.engine.clone().with_attachment_dir(folder.path());
    let id = world.id("demo-02");
    engine.body(id).await.unwrap();
    let attachments = world.store.attachments(id).unwrap();
    assert_eq!(attachments.len(), 2);
    let file = attachments
        .iter()
        .find(|attachment| !attachment.is_inline)
        .unwrap();
    assert_eq!(file.local_path, None);
    world.source.clear_calls();

    let path = engine.attachment_file(file.id).await.unwrap();
    assert!(path.starts_with(folder.path()), "{}", path.display());
    assert_eq!(path.file_name().unwrap(), "settings.png");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len() as i64, file.size);
    assert!(bytes.starts_with(b"\x89PNG"));
    assert_eq!(world.source.calls(), ["attachment demo-02 demo-02-a1"]);

    // The second time it comes from the disk, also without network.
    world.source.set_offline(true);
    assert_eq!(engine.attachment_file(file.id).await.unwrap(), path);
    assert_eq!(engine.attachment_bytes(file.id).await.unwrap(), bytes);
    assert_eq!(world.source.calls().len(), 1);

    // A file removed behind Rustlook's back is fetched again.
    world.source.set_offline(false);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(engine.attachment_file(file.id).await.unwrap(), path);
    assert!(path.is_file());
}

#[tokio::test]
async fn two_attachments_with_the_same_name_do_not_overwrite_each_other() {
    let world = World::synced().await;
    let folder = tempfile::tempdir().unwrap();
    let engine = world.engine.clone().with_attachment_dir(folder.path());
    world.source.add_attachments(
        "demo-01",
        vec![
            rustlook_store::NewAttachment {
                remote_id: "same-1".into(),
                name: "../notes.txt".into(),
                mime_type: "text/plain".into(),
                size: 3,
                ..Default::default()
            },
            rustlook_store::NewAttachment {
                remote_id: "same-2".into(),
                name: "../notes.txt".into(),
                mime_type: "text/plain".into(),
                size: 3,
                ..Default::default()
            },
        ],
    );
    world
        .source
        .set_attachment_content("same-1", b"one".to_vec());
    world
        .source
        .set_attachment_content("same-2", b"two".to_vec());
    let id = world.id("demo-01");
    engine.body(id).await.unwrap();
    let attachments = world.store.attachments(id).unwrap();
    let first = engine.attachment_file(attachments[0].id).await.unwrap();
    let second = engine.attachment_file(attachments[1].id).await.unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&first).unwrap(), b"one");
    assert_eq!(std::fs::read(&second).unwrap(), b"two");
    // The name a mail gives never leads out of the folder of the attachments.
    for path in [&first, &second] {
        assert!(path.starts_with(folder.path()), "{}", path.display());
        assert_eq!(path.file_name().unwrap(), "_notes.txt");
    }
}

#[tokio::test]
async fn an_attachment_that_cannot_be_fetched_is_an_error_not_an_empty_file() {
    let world = World::synced().await;
    let folder = tempfile::tempdir().unwrap();
    let engine = world.engine.clone().with_attachment_dir(folder.path());
    let id = world.id("demo-02");
    engine.body(id).await.unwrap();
    let file = world.store.attachments(id).unwrap().remove(0);
    world.source.set_offline(true);
    let error = engine.attachment_file(file.id).await.unwrap_err();
    assert!(matches!(error, EngineError::Source(_)), "{error:?}");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    assert!(matches!(
        engine.attachment_file(987_654).await,
        Err(EngineError::UnknownAttachment(987_654))
    ));
}

// ---------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------

use rustlook_core::source::Writes;

#[tokio::test]
async fn each_kind_of_change_is_allowed_on_its_own() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    let inbox = world.folder(FolderKind::Inbox).id;
    let engine = |writes: Writes| {
        MailEngine::new(
            world.store.clone(),
            world.source.clone(),
            options(50, 50, 20),
        )
        .allowing(writes)
    };
    let refused =
        |outcome: Result<usize, EngineError>| matches!(outcome, Err(EngineError::ReadOnly));

    // Marks only: read marks and flags pass, nothing moves, nothing is written.
    let marks = engine(Writes {
        marks: true,
        ..Writes::NONE
    });
    assert!(!marks.is_read_only());
    assert_eq!(marks.mark_read(&[id], true).unwrap(), 1);
    assert_eq!(marks.set_flagged(&[id], false).unwrap(), 1);
    assert!(refused(marks.archive(&[id])));
    assert!(refused(marks.delete(&[id])));
    assert!(refused(marks.move_to(&[id], inbox)));
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi");
    assert!(matches!(
        marks.save_draft(world.account, &mut draft).await,
        Err(EngineError::ReadOnly)
    ));

    // Drafts without sending: a message can be written and kept, and cannot leave.
    let drafts = engine(Writes {
        drafts: true,
        ..Writes::NONE
    });
    drafts.save_draft(world.account, &mut draft).await.unwrap();
    assert!(matches!(
        drafts.send_draft(world.account, &mut draft).await,
        Err(EngineError::ReadOnly)
    ));
    assert!(refused(drafts.mark_read(&[id], false)));
    assert!(
        !world
            .source
            .calls()
            .iter()
            .any(|call| call.starts_with("send_draft"))
    );
    // Its own draft can still be thrown away.
    drafts.discard_draft(world.account, &draft).await.unwrap();
    assert!(
        world
            .source
            .server_message(draft.remote_id.as_deref().unwrap())
            .is_none()
    );

    // Sending needs both: the message is saved before it leaves.
    let send_only = engine(Writes {
        send: true,
        ..Writes::NONE
    });
    let mut other = new_draft("ada.lovelace@example.com", "Hello", "Hi");
    assert!(matches!(
        send_only.send_draft(world.account, &mut other).await,
        Err(EngineError::ReadOnly)
    ));
}

#[tokio::test]
async fn changed_settings_are_read_back_and_replies_need_their_own_permission() {
    use rustlook_core::source::{Area, Key, Settings, Value};
    let world = World::synced().await;
    let engine = MailEngine::new(
        world.store.clone(),
        world.source.clone(),
        options(50, 50, 20),
    )
    .allowing(Writes {
        settings: true,
        ..Writes::NONE
    });
    let changes = Settings::from([(Key::UndoSend, Value::Number(10))]);
    let now = engine.change_settings(Area::Mail, &changes).await.unwrap();
    assert_eq!(now[&Key::UndoSend], Value::Number(10));
    assert!(now.keys().all(|key| key.area() == Area::Mail));

    let reply = Settings::from([(Key::ReplyState, Value::Choice("on"))]);
    assert!(matches!(
        engine.change_settings(Area::Replies, &reply).await,
        Err(EngineError::ReadOnly)
    ));
    assert_eq!(
        world.source.server_settings()[&Key::ReplyState],
        Value::Choice("off")
    );
}

#[tokio::test]
async fn a_draft_just_sent_does_not_come_back_while_the_server_still_lists_it() {
    let world = World::synced().await;
    let mut draft = new_draft("ada.lovelace@example.com", "Hello", "Hi Ada");
    world
        .engine
        .send_draft(world.account, &mut draft)
        .await
        .unwrap();
    let remote_id = draft.remote_id.clone().unwrap();
    // A real server keeps the draft in its folder for a moment after accepting the send.
    world.source.relocate_message(&remote_id, "drafts");
    world
        .source
        .edit_message(&remote_id, |header| header.is_draft = true);

    world.engine.sync(world.account).await.unwrap();
    assert!(
        !world.cached(&remote_id),
        "the sent draft stays out of the list"
    );

    // Once the server has filed it, it shows in the sent items like any sent message.
    world.source.relocate_message(&remote_id, "sent");
    world
        .source
        .edit_message(&remote_id, |header| header.is_draft = false);
    world.engine.sync(world.account).await.unwrap();
    assert_eq!(
        world.message(&remote_id).folder_id,
        world.folder(FolderKind::Sent).id
    );
}

#[tokio::test]
async fn the_styling_of_a_message_is_kept_for_a_view_that_can_draw_it() {
    let world = World::synced().await;
    world.source.add_message(
        "inbox",
        NewMessage {
            remote_id: "styled".into(),
            subject: "Sale".into(),
            sender: Recipient::new("Shop", "shop@example.com"),
            received_at: Some(NOW),
            ..NewMessage::default()
        },
        BodyContent::Html(
            r##"<table bgcolor="#0f6cbd"><tr><td style="color:#fff;font-size:22px">Sale <script>alert(1)</script></td></tr></table>"##
                .into(),
        ),
    );
    world.engine.sync(world.account).await.unwrap();
    let id = world.id("styled");
    let body = world.engine.body(id).await.unwrap();
    // The plain body, for the native rendering, the search and the quotes, has no colours.
    assert!(
        !body.html.contains("bgcolor") && !body.html.contains("color:#fff"),
        "{}",
        body.html
    );
    assert_eq!(body.text.trim(), "Sale");
    // The styled one keeps them, and still nothing that runs.
    let rich = body.rich.expect("the styling is kept");
    assert!(
        rich.contains(r##"bgcolor="#0f6cbd""##) && rich.contains("color:#fff"),
        "{rich}"
    );
    assert!(
        !rich.contains("script") && !rich.contains("alert"),
        "{rich}"
    );
}

#[tokio::test]
async fn a_body_cached_without_its_styling_is_fetched_again_when_possible() {
    let world = World::synced().await;
    let id = world.id("demo-01");
    // As a cache written by an earlier version: a plain body only.
    world
        .store
        .set_body(id, "<p>Old plain body</p>", "Old plain body")
        .unwrap();
    world.source.set_offline(true);
    let offline = world.engine.body(id).await.unwrap();
    assert_eq!(
        offline.html, "<p>Old plain body</p>",
        "offline, the plain body does"
    );
    assert_eq!(offline.rich, None);

    world.source.set_offline(false);
    world.source.clear_calls();
    let upgraded = world.engine.body(id).await.unwrap();
    assert!(upgraded.rich.is_some());
    assert!(upgraded.html.contains("release plan"), "{}", upgraded.html);
    // Once it has its styling, the cache answers alone.
    world.engine.body(id).await.unwrap();
    assert_eq!(world.source.calls(), ["body demo-01"]);
}

// ---------------------------------------------------------------------------------------
// Photos
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn a_photo_and_its_absence_are_asked_for_once_and_kept_offline() {
    let world = World::synced().await;
    let grace = world
        .engine
        .photo(world.account, "grace.hopper@example.com")
        .await
        .unwrap()
        .expect("Grace has a photo");
    assert!(grace.starts_with(b"\x89PNG"));
    assert_eq!(
        world
            .engine
            .photo(world.account, "Build.Bot@example.com")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        world.source.calls(),
        [
            "photo grace.hopper@example.com",
            "photo Build.Bot@example.com"
        ]
    );

    // Asked again: the cache answers, even offline.
    world.source.clear_calls();
    world.source.set_offline(true);
    assert_eq!(
        world
            .engine
            .photo(world.account, "GRACE.HOPPER@example.com")
            .await
            .unwrap(),
        Some(grace)
    );
    assert_eq!(
        world
            .engine
            .photo(world.account, "build.bot@example.com")
            .await
            .unwrap(),
        None
    );
    assert!(world.source.calls().is_empty());
    assert!(
        world
            .engine
            .photo(world.account, "ada.lovelace@example.com")
            .await
            .is_err(),
        "never asked, and the server is away"
    );
}

// ---------------------------------------------------------------------------------------
// Meetings
// ---------------------------------------------------------------------------------------

/// The demo mailbox with its messages about meetings, after a sync.
async fn with_meetings() -> World {
    let world = World::new(0, options(50, 50, 20)).await;
    world.source.add_sample_meetings(NOW);
    world.engine.sync(world.account).await.unwrap();
    world.source.clear_calls();
    world
}

#[tokio::test]
async fn an_invitation_tells_its_meeting_and_the_cache_keeps_it() {
    let world = with_meetings().await;
    let id = world.id("demo-invitation");
    assert_eq!(
        world.message("demo-invitation").kind,
        Some(MessageKind::Invitation)
    );
    world.engine.body(id).await.unwrap();
    let meeting = world.engine.meeting(id).await.unwrap().unwrap();
    assert_eq!(meeting.location, "Room Turing");
    assert_eq!(meeting.standing, Standing::Unanswered);
    assert_eq!(
        meeting.join_url.as_deref(),
        Some("https://teams.microsoft.com/l/meetup-join/demo"),
        "found in the text of the invitation"
    );

    world.source.set_offline(true);
    assert_eq!(
        world.engine.meeting(id).await.unwrap().as_ref(),
        Some(&meeting),
        "offline, the cache answers"
    );
    assert!(
        world.engine.meeting(world.id("demo-series")).await.is_err(),
        "never read, and the server is away"
    );
    assert_eq!(
        world.engine.meeting(world.id("demo-02")).await.unwrap(),
        None,
        "a message like any other asks nothing"
    );
}

#[tokio::test]
async fn an_answer_goes_out_once_after_what_was_waiting() {
    let world = with_meetings().await;
    let id = world.id("demo-invitation");
    world.engine.meeting(id).await.unwrap();
    world.engine.mark_read(&[id], true).unwrap();
    world.source.clear_calls();
    let reply = MeetingReply {
        comment: "See you there".into(),
        ..MeetingReply::new(MeetingAnswer::Accept)
    };
    world.engine.answer_meeting(id, &reply).await.unwrap();
    let calls = world.source.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[1], "answer_meeting demo-invitation");
    assert_eq!(
        world.source.answers(),
        [("demo-invitation".to_owned(), reply)]
    );
    assert_eq!(
        world.engine.cached_meeting(id).unwrap().unwrap().standing,
        Standing::Accepted
    );
}

#[tokio::test]
async fn an_answer_that_fails_is_not_tried_again() {
    let world = with_meetings().await;
    let id = world.id("demo-invitation");
    world.engine.meeting(id).await.unwrap();
    world.source.set_offline(true);
    let reply = MeetingReply::new(MeetingAnswer::Decline);
    assert!(world.engine.answer_meeting(id, &reply).await.is_err());
    world.source.set_offline(false);
    world.engine.sync(world.account).await.unwrap();
    assert!(world.source.answers().is_empty());
    assert_eq!(
        world.engine.cached_meeting(id).unwrap().unwrap().standing,
        Standing::Unanswered
    );
}

#[tokio::test]
async fn only_what_calls_for_an_answer_gets_one() {
    let world = with_meetings().await;
    let accept = MeetingReply::new(MeetingAnswer::Accept);
    for other in ["demo-02", "demo-answer", "demo-cancelled"] {
        let error = world
            .engine
            .answer_meeting(world.id(other), &accept)
            .await
            .unwrap_err();
        assert!(matches!(error, EngineError::NotThatMeeting(_)), "{error}");
    }
    let nonsense = MeetingReply {
        proposed: Some((NOW, NOW - HOUR)),
        ..MeetingReply::new(MeetingAnswer::Tentative)
    };
    let error = world
        .engine
        .answer_meeting(world.id("demo-invitation"), &nonsense)
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::WrongProposal), "{error}");
    assert!(world.source.answers().is_empty());
    assert!(
        world.source.calls().is_empty(),
        "{:?}",
        world.source.calls()
    );
}

#[tokio::test]
async fn a_meeting_called_off_leaves_the_calendar_and_its_message_the_inbox() {
    let world = with_meetings().await;
    let id = world.id("demo-cancelled");
    world.engine.meeting(id).await.unwrap();
    world.engine.remove_meeting(id).await.unwrap();
    assert!(!world.engine.cached_meeting(id).unwrap().unwrap().can_remove);
    let error = world
        .engine
        .remove_meeting(world.id("demo-invitation"))
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::NotThatMeeting(_)), "{error}");
}

#[tokio::test]
async fn a_message_cached_before_meetings_were_known_is_looked_at_once_more() {
    let world = World::new(0, options(50, 50, 20)).await;
    // As in a cache of an earlier version: the list did not say what the message is.
    world
        .source
        .edit_message("demo-02", |message| message.kind = None);
    world.engine.sync(world.account).await.unwrap();
    let id = world.id("demo-02");
    let store = &world.store;
    store.set_body(id, "<p>Kept</p>", "Kept").unwrap();
    store.set_rich_body(id, "<p>Kept</p>").unwrap();
    store.set_sender_internal(id, false).unwrap();
    assert_eq!(world.message("demo-02").kind, None);

    world.source.set_offline(true);
    let kept = world.engine.body(id).await.unwrap();
    assert_eq!(kept.html, "<p>Kept</p>", "offline, it still opens");
    world.source.set_offline(false);
    world.engine.body(id).await.unwrap();
    assert_eq!(world.message("demo-02").kind, Some(MessageKind::Message));

    world.source.clear_calls();
    world.engine.body(id).await.unwrap();
    assert!(world.source.calls().is_empty(), "known from now on");
}

// ---------------------------------------------------------------------------------------
// Calendar
// ---------------------------------------------------------------------------------------

/// 2027-01-11T00:00:00Z, the Monday before [`NOW`], and the one after.
const WEEK: (i64, i64) = (1_799_625_600_000, 1_799_625_600_000 + 7 * 86_400_000);

/// The demo mailbox with its calendar, once the week was read.
async fn with_events() -> World {
    let world = World::new(0, options(50, 50, 20)).await;
    world
        .source
        .add_sample_events(NOW, &jiff::tz::TimeZone::UTC);
    let (from, to) = WEEK;
    world.engine.events(world.account, from, to).await.unwrap();
    world.source.clear_calls();
    world
}

fn subjects(cached: &rustlook_core::store::CachedEvents) -> Vec<&str> {
    let subjects = cached.events.iter().map(|event| event.subject.as_str());
    subjects.filter(|subject| *subject != "Stand-up").collect()
}

#[tokio::test]
async fn a_week_of_the_calendar_is_read_once_and_known_offline() {
    let world = with_events().await;
    world.source.set_offline(true);
    let (from, to) = WEEK;
    assert!(world.engine.events(world.account, from, to).await.is_err());
    let cached = world.engine.cached_events(world.account, from, to).unwrap();
    assert_eq!(
        subjects(&cached),
        [
            "Sprint planning",
            "Write the release notes",
            "Team offsite",
            "Canceled: Budget review",
            "Release plan review",
            "Reading group",
        ]
    );
    assert!(cached.fetched_at.is_some());
}

#[tokio::test]
async fn an_event_taken_out_elsewhere_goes_and_a_failure_takes_nothing() {
    let world = with_events().await;
    let (from, to) = WEEK;
    world.source.remove_event("event-review");
    world.source.break_calendar(true);
    assert!(world.engine.events(world.account, from, to).await.is_err());
    let has = |cached: &rustlook_core::store::CachedEvents| {
        subjects(cached).contains(&"Release plan review")
    };
    assert!(has(&world
        .engine
        .cached_events(world.account, from, to)
        .unwrap()));
    world.source.break_calendar(false);
    assert!(!has(&world
        .engine
        .events(world.account, from, to)
        .await
        .unwrap()));
}

#[tokio::test]
async fn a_calendar_that_cannot_be_read_does_not_hold_the_mail_back() {
    let world = World::new(0, options(50, 50, 20)).await;
    world.source.break_calendar(true);
    assert!(world.engine.sync(world.account).await.is_ok());
}

#[tokio::test]
async fn an_event_only_offers_the_page_of_a_known_service_to_join() {
    let world = World::new(0, options(50, 50, 20)).await;
    let (from, to) = WEEK;
    let event = |id: &str, url: &str| rustlook_core::store::Event {
        remote_id: id.into(),
        start: from,
        end: from + 1000,
        join_url: Some(url.into()),
        ..Default::default()
    };
    world
        .source
        .add_event(event("good", "https://acme.zoom.us/j/1"));
    world
        .source
        .add_event(event("bad", "https://example.net/j/1"));
    let read = world.engine.events(world.account, from, to).await.unwrap();
    let urls: Vec<Option<&str>> = read
        .events
        .iter()
        .map(|it| it.join_url.as_deref())
        .collect();
    assert_eq!(urls, [Some("https://acme.zoom.us/j/1"), None]);
}

#[tokio::test]
async fn an_opened_event_says_who_comes_and_the_cache_keeps_it() {
    let world = with_events().await;
    let open = || world.engine.event_details(world.account, "event-review");
    let details = open().await.unwrap();
    assert_eq!(details.attendees.len(), 3);
    assert!(details.notes.contains("Who tests what") && !details.notes.contains('<'));
    world.source.set_offline(true);
    assert_eq!(open().await.unwrap(), details);
    let never_opened = world.engine.event_details(world.account, "event-reading");
    assert!(never_opened.await.is_err());
}

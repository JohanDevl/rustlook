//! The sync against Outlook Web's answers, from fixtures: no network, no browser.
//!
//! A mock bridge answers each call with the anonymized fixture of that call. Everything from
//! the JSON of Outlook Web to the rows of the cache is exercised.

use std::sync::Arc;

use rustlook_bridge::{BridgeError, MockBridge, Request, Response, SessionState};
use rustlook_core::engine::{EngineError, MailEngine, SyncOptions};
use rustlook_core::owa_source::OwaSource;
use rustlook_core::source::SourceError;
use rustlook_store::{FolderKind, Importance, SearchQuery, Store};
use serde_json::{Value, json};

fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owa")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn empty_page() -> Value {
    json!({"Body": {"ResponseMessages": {"Items": [{
        "ResponseClass": "Success",
        "RootFolder": {"Items": [], "TotalItemsInView": 0, "IncludesLastItemInRange": true}
    }]}}})
}

/// Outlook Web as the fixtures describe it: one inbox with four messages.
fn outlook_web() -> MockBridge {
    let inbox = fixture("find-folder.json")["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]
        ["Folders"][0]["FolderId"]["Id"]
        .as_str()
        .unwrap()
        .to_owned();
    MockBridge::new(move |request: &Request| {
        assert!(
            request.with_session,
            "every call borrows the session of the page"
        );
        if request.url == "/api/beta/me" {
            return Ok(Response::ok(fixture("me.json")));
        }
        let body = &request.body.as_ref().expect("a service call has a payload")["Body"];
        let answer = match request.headers["Action"].as_str() {
            "FindFolder" => fixture("find-folder.json"),
            "FindItem" => {
                let first_page = body["Paging"]["Offset"] == 0;
                if body["ParentFolderIds"][0]["Id"] == inbox.as_str() && first_page {
                    fixture("find-item.json")
                } else {
                    empty_page()
                }
            }
            "GetItem" => fixture("get-item.json"),
            other => panic!("unexpected call to {other}"),
        };
        Ok(Response::ok(answer))
    })
}

struct World {
    bridge: Arc<MockBridge>,
    store: Arc<Store>,
    engine: MailEngine,
    account: i64,
}

async fn synced() -> World {
    let bridge = Arc::new(outlook_web());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let source = Arc::new(OwaSource::new(bridge.clone()));
    let engine = MailEngine::new(store.clone(), source, SyncOptions::default()).read_only();
    let account = engine.identify().await.unwrap().id;
    engine.sync(account).await.unwrap();
    World {
        bridge,
        store,
        engine,
        account,
    }
}

#[tokio::test]
async fn the_owner_of_the_mailbox_becomes_the_account() {
    let world = synced().await;
    let account = world.store.account(world.account).unwrap().unwrap();
    assert_eq!(account.address, "ada.lovelace@example.com");
    assert_eq!(account.display_name, "Ada Lovelace");
}

#[tokio::test]
async fn only_mail_folders_are_kept_the_usual_ones_first_children_under_their_parent() {
    let world = synced().await;
    let folders = world.store.folders(world.account).unwrap();
    let names: Vec<&str> = folders.iter().map(|folder| folder.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Boîte de réception",
            "Projets",
            "Rustlook",
            "Brouillons",
            "Éléments envoyés",
            "Éléments supprimés",
            "Courrier indésirable",
            "Archive",
            "Boîte d'envoi",
            "Clients",
            "Historique des conversations",
            "Sans classe",
        ],
        "no calendar, contacts, notes or tasks; no sync issues; sorted"
    );
    let kinds: Vec<FolderKind> = folders.iter().map(|folder| folder.kind).collect();
    assert_eq!(
        &kinds[..8],
        [
            FolderKind::Inbox,
            FolderKind::Custom,
            FolderKind::Custom,
            FolderKind::Drafts,
            FolderKind::Sent,
            FolderKind::Deleted,
            FolderKind::Junk,
            FolderKind::Archive,
        ]
    );
    let inbox = &folders[0];
    assert_eq!((inbox.total_count, inbox.unread_count), (1240, 3));
    assert_eq!(
        inbox.parent_remote_id, None,
        "top-level folders have no parent"
    );
    assert_eq!(
        folders[1].parent_remote_id.as_deref(),
        Some(inbox.remote_id.as_str())
    );
    assert_eq!(
        folders[2].parent_remote_id.as_deref(),
        Some(folders[1].remote_id.as_str())
    );
}

#[tokio::test]
async fn the_messages_of_the_inbox_are_cached_with_what_the_list_shows() {
    let world = synced().await;
    let inbox = world
        .store
        .folder_by_kind(world.account, FolderKind::Inbox)
        .unwrap()
        .unwrap();
    let messages = world.store.messages_in_folder(inbox.id, 50, 0).unwrap();
    assert_eq!(messages.len(), 4);
    let first = &messages[0];
    assert_eq!(first.subject, "Plan de livraison 0.2");
    assert_eq!(first.sender.name, "Grace Hopper");
    assert_eq!(first.sender.address, "grace.hopper@example.com");
    assert_eq!(first.received_at, Some(1_797_412_620_000));
    assert!(!first.is_read && first.is_flagged);
    assert_eq!(first.importance, Importance::High);
    assert_eq!(first.to[0].name, "Ada Lovelace");
    assert!(messages[1].has_attachments);
    assert!(messages[3].is_draft);

    let hits = world
        .store
        .search(
            world.account,
            None,
            &SearchQuery::parse("from:grace livraison", 0),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn opening_a_message_brings_its_body_recipients_and_attachments() {
    let world = synced().await;
    let inbox = world
        .store
        .folder_by_kind(world.account, FolderKind::Inbox)
        .unwrap()
        .unwrap();
    let id = world.store.messages_in_folder(inbox.id, 1, 0).unwrap()[0].id;
    let body = world.engine.body(id).await.unwrap();
    assert!(body.html.contains("<b>presque prêt</b>"), "{}", body.html);
    assert!(
        body.text.contains("Le plan de livraison est presque prêt."),
        "{}",
        body.text
    );

    let message = world.store.message(id).unwrap().unwrap();
    assert_eq!(message.to.len(), 2);
    assert_eq!(message.to[1].address, "alan.turing@example.com");
    assert_eq!(message.cc[0].name, "Équipe");
    let attachments = world.store.attachments(id).unwrap();
    assert_eq!(attachments.len(), 2);
    assert_eq!(attachments[0].name, "rapport.pdf");
    assert!(attachments[1].is_inline);
}

#[tokio::test]
async fn a_second_sync_changes_nothing() {
    let world = synced().await;
    let report = world.engine.sync(world.account).await.unwrap();
    assert!(!report.changed_anything());
}

#[tokio::test]
async fn a_read_only_mailbox_is_never_written_to() {
    let world = synced().await;
    let inbox = world
        .store
        .folder_by_kind(world.account, FolderKind::Inbox)
        .unwrap()
        .unwrap();
    let message = world
        .store
        .messages_in_folder(inbox.id, 1, 0)
        .unwrap()
        .remove(0);
    world.engine.body(message.id).await.unwrap();

    for refused in [
        world.engine.mark_read(&[message.id], true),
        world.engine.set_flagged(&[message.id], false),
        world.engine.archive(&[message.id]),
        world.engine.delete(&[message.id]),
        world.engine.move_to(&[message.id], inbox.id),
    ] {
        assert!(matches!(refused, Err(EngineError::ReadOnly)), "{refused:?}");
    }
    // Nothing changed in the cache, nothing waits in the outbox, and nothing but reads went
    // to Outlook Web.
    assert_eq!(
        world.store.message(message.id).unwrap().unwrap().is_read,
        message.is_read
    );
    assert_eq!(world.store.pending_outbox_count(world.account).unwrap(), 0);
    for request in world.bridge.requests() {
        let action = request
            .headers
            .get("Action")
            .map(String::as_str)
            .unwrap_or("GET");
        assert!(
            ["GET", "FindFolder", "FindItem", "GetItem"].contains(&action),
            "{action} is not a read"
        );
    }
}

#[tokio::test]
async fn an_expired_session_is_told_apart_from_a_refusal() {
    let bridge = Arc::new(outlook_web());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = MailEngine::new(
        store,
        Arc::new(OwaSource::new(bridge.clone())),
        SyncOptions::default(),
    );
    bridge.set_session_state(SessionState::Expired);
    let error = engine.identify().await.unwrap_err();
    assert!(
        matches!(error, EngineError::Source(SourceError::SignInRequired)),
        "{error}"
    );

    let refusing = Arc::new(MockBridge::new(|_| {
        Err(BridgeError::Service {
            code: "ErrorAccessDenied".into(),
            message: "Access is denied.".into(),
        })
    }));
    let engine = MailEngine::new(
        Arc::new(Store::open_in_memory().unwrap()),
        Arc::new(OwaSource::new(refusing)),
        SyncOptions::default(),
    );
    let error = engine.identify().await.unwrap_err();
    assert!(
        matches!(&error, EngineError::Source(SourceError::Refused(text)) if text.contains("ErrorAccessDenied")),
        "{error}"
    );
}

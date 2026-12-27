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

// ---------------------------------------------------------------------------------------
// Writes: closed by default, opened one kind at a time
// ---------------------------------------------------------------------------------------

use rustlook_core::compose::{CarriedFile, ComposeKind, Draft};
use rustlook_core::owa_source::Writes;
use rustlook_core::source::MailSource;
use rustlook_store::Recipient;

/// Outlook Web answering writes the way the captured answers look.
fn writable_outlook_web() -> MockBridge {
    MockBridge::new(|request: &Request| {
        let answer = match request.headers["Action"].as_str() {
            "CreateItem" => fixture("create-item.json"),
            "UpdateItem" => {
                let body = &request.body.as_ref().unwrap()["Body"];
                let sending = body["MessageDisposition"] == "SendAndSaveCopy";
                let id = body["ItemChanges"][0]["ItemId"]["Id"].clone();
                let items = if sending {
                    Value::Null
                } else {
                    json!([{"ItemId": {"Id": id, "ChangeKey": "CK-next"}}])
                };
                json!({"Body": {"ResponseMessages": {"Items": [
                    {"ResponseClass": "Success", "ResponseCode": "NoError", "Items": items}
                ]}}})
            }
            "MoveItem" => json!({"Body": {"ResponseMessages": {"Items": [
                {"ResponseClass": "Success", "Items": [{"ItemId": {"Id": "MOVED-1"}}]}
            ]}}}),
            "DeleteItem" => json!({"Body": {"ResponseMessages": {"Items": [
                {"ResponseClass": "Success", "ResponseCode": "NoError"}
            ]}}}),
            other => panic!("unexpected call to {other}"),
        };
        Ok(Response::ok(answer))
    })
}

fn outgoing(remote_id: Option<&str>) -> rustlook_core::compose::OutgoingMessage {
    let mut draft = Draft::new();
    draft.to = vec![Recipient::new("Ada Lovelace", "ada.lovelace@example.com")];
    draft.subject = "Plan".into();
    draft.body = "Bonjour".into();
    draft.remote_id = remote_id.map(str::to_owned);
    draft.outgoing(0)
}

fn actions(bridge: &MockBridge) -> Vec<String> {
    bridge
        .requests()
        .iter()
        .map(|request| {
            let disposition = request.body.as_ref().unwrap()["Body"]["MessageDisposition"]
                .as_str()
                .map(|disposition| format!(" {disposition}"))
                .unwrap_or_default();
            format!("{}{disposition}", request.headers["Action"])
        })
        .collect()
}

#[tokio::test]
async fn by_default_no_write_ever_reaches_outlook_web() {
    let bridge = Arc::new(writable_outlook_web());
    let source = OwaSource::new(bridge.clone());
    let ids = ["ITEM".to_owned()];
    let refused = [
        source.set_read(&ids, true).await.is_err(),
        source.set_flagged(&ids, true).await.is_err(),
        source.move_messages(&ids, "FOLDER").await.is_err(),
        source.delete_messages(&ids).await.is_err(),
        source.save_draft(&outgoing(None)).await.is_err(),
        source.send_draft(&outgoing(Some("DRAFT"))).await.is_err(),
    ];
    assert_eq!(refused, [true; 6]);
    assert!(bridge.requests().is_empty(), "{:?}", actions(&bridge));
}

#[tokio::test]
async fn each_kind_of_write_is_opened_on_its_own() {
    let bridge = Arc::new(writable_outlook_web());
    let source = OwaSource::new(bridge.clone()).allowing(Writes {
        marks: true,
        ..Writes::NONE
    });
    let ids = ["ITEM".to_owned()];
    source.set_read(&ids, true).await.unwrap();
    source.set_flagged(&ids, false).await.unwrap();
    assert!(source.move_messages(&ids, "FOLDER").await.is_err());
    assert!(source.delete_messages(&ids).await.is_err());
    assert!(source.save_draft(&outgoing(None)).await.is_err());
    assert!(source.send_draft(&outgoing(Some("DRAFT"))).await.is_err());
    assert_eq!(
        actions(&bridge),
        ["UpdateItem SaveOnly", "UpdateItem SaveOnly"]
    );

    // Drafts without sending: a message can be written and saved, and still not leave.
    let bridge = Arc::new(writable_outlook_web());
    let source = OwaSource::new(bridge.clone()).allowing(Writes {
        drafts: true,
        ..Writes::NONE
    });
    let saved = source.save_draft(&outgoing(None)).await.unwrap();
    assert!(saved.change_key.is_some());
    let again = source
        .save_draft(&outgoing(Some(&saved.remote_id)))
        .await
        .unwrap();
    assert_eq!(again.remote_id, saved.remote_id);
    assert_eq!(again.change_key.as_deref(), Some("CK-next"));
    assert!(
        source
            .send_draft(&outgoing(Some(&saved.remote_id)))
            .await
            .is_err()
    );
    assert_eq!(
        actions(&bridge),
        ["CreateItem SaveOnly", "UpdateItem SaveOnly"]
    );
}

#[tokio::test]
async fn with_every_write_open_a_message_is_saved_sent_moved_and_deleted() {
    let bridge = Arc::new(writable_outlook_web());
    let source = OwaSource::new(bridge.clone()).allowing(Writes {
        attachments: false,
        ..Writes::ALL
    });
    let saved = source.save_draft(&outgoing(None)).await.unwrap();
    source
        .send_draft(&outgoing(Some(&saved.remote_id)))
        .await
        .unwrap();
    let ids = ["ITEM-1".to_owned(), "ITEM-2".to_owned()];
    let moved = source.move_messages(&ids, "FOLDER").await.unwrap();
    assert_eq!(moved, [Some("MOVED-1".to_owned()), None]);
    source.delete_messages(&ids).await.unwrap();
    assert_eq!(
        actions(&bridge),
        [
            "CreateItem SaveOnly",
            "UpdateItem SendAndSaveCopy",
            "MoveItem",
            "DeleteItem"
        ]
    );
    // The one request that sends is the only one with a sending disposition, and none of
    // them is ever replayed by the queue.
    for request in bridge.requests() {
        assert!(!request.idempotent, "{}", request.label);
    }

    // Without the right to send files, a draft with files is saved (its text), but never
    // sent without them.
    let mut with_file = outgoing(Some(&saved.remote_id));
    with_file.attachments.push(file("report.pdf", "report.pdf"));
    source.save_draft(&with_file).await.unwrap();
    let error = source.send_draft(&with_file).await.unwrap_err();
    assert!(error.to_string().contains("sending files"), "{error}");
    assert_eq!(
        actions(&bridge).last().map(String::as_str),
        Some("UpdateItem SaveOnly"),
        "nothing was sent"
    );
}

fn file(
    path: impl Into<std::path::PathBuf>,
    name: &str,
) -> rustlook_core::compose::DraftAttachment {
    rustlook_core::compose::DraftAttachment {
        path: path.into(),
        name: name.into(),
        size: 10,
        mime_type: "application/pdf".into(),
    }
}

#[tokio::test]
async fn files_go_to_the_draft_before_it_is_sent_each_once() {
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.pdf");
    std::fs::write(&report, b"%PDF-1.7 report").unwrap();
    let bridge = Arc::new(MockBridge::new(|request: &Request| {
        let body = &request.body.as_ref().unwrap()["Body"];
        let answer = match request.headers["Action"].as_str() {
            // The draft already has one of the files: a send that failed half-way.
            "GetItem" => json!({"Body": {"ResponseMessages": {"Items": [
                {"ResponseClass": "Success", "Items": [{
                    "Body": {"BodyType": "HTML", "Value": "<p>Bonjour</p>"},
                    "Attachments": [{"AttachmentId": {"Id": "A1"}, "Name": "agenda.pdf", "IsInline": false, "Size": 10}]
                }]}
            ]}}}),
            "CreateAttachment" => {
                assert_eq!(body["ParentItemId"]["ChangeKey"], "CK-saved");
                json!({"Body": {"ResponseMessages": {"Items": [
                    {"ResponseClass": "Success", "Attachments": [{"AttachmentId": {"Id": "A2", "RootItemId": "DRAFT", "RootItemChangeKey": "CK-with-files"}}]}
                ]}}})
            }
            "UpdateItem" => {
                assert_eq!(
                    body["ItemChanges"][0]["ItemId"]["ChangeKey"], "CK-with-files",
                    "the draft is sent in the version that has its files"
                );
                json!({"Body": {"ResponseMessages": {"Items": [
                    {"ResponseClass": "Success", "ResponseCode": "NoError", "Items": null}
                ]}}})
            }
            other => panic!("unexpected call to {other}"),
        };
        Ok(Response::ok(answer))
    }));
    let source = OwaSource::new(bridge.clone()).allowing(Writes::ALL);
    let mut message = outgoing(Some("DRAFT"));
    message.change_key = Some("CK-saved".into());
    message.attachments = vec![
        file("agenda.pdf", "agenda.pdf"),
        file(&report, "report.pdf"),
    ];
    source.send_draft(&message).await.unwrap();
    assert_eq!(
        actions(&bridge),
        ["GetItem", "CreateAttachment", "UpdateItem SendAndSaveCopy"]
    );
    let requests = bridge.requests();
    let sent_file = &requests[1].body.as_ref().unwrap()["Body"]["Attachments"][0];
    assert_eq!(sent_file["Name"], "report.pdf");
    assert_eq!(sent_file["Content"], "JVBERi0xLjcgcmVwb3J0");

    // A file that cannot be read stops the send: nothing leaves without it.
    let bridge = Arc::new(MockBridge::new(|request: &Request| {
        match request.headers["Action"].as_str() {
            "GetItem" => Ok(Response::ok(
                json!({"Body": {"ResponseMessages": {"Items": [
                    {"ResponseClass": "Success", "Items": [{"Body": {"BodyType": "HTML", "Value": ""}}]}
                ]}}}),
            )),
            other => panic!("unexpected call to {other}"),
        }
    }));
    let source = OwaSource::new(bridge.clone()).allowing(Writes::ALL);
    message.attachments = vec![file(folder.path().join("gone.pdf"), "gone.pdf")];
    let error = source.send_draft(&message).await.unwrap_err();
    assert!(error.to_string().contains("gone.pdf"), "{error}");
    assert_eq!(actions(&bridge), ["GetItem"]);
}

fn answer_to(kind: ComposeKind) -> rustlook_core::compose::OutgoingMessage {
    let mut message = outgoing(None);
    message.kind = kind;
    message.reference = Some("ORIGINAL".into());
    message
}

/// Outlook Web with a message to answer, which has one file. `create` answers `CreateItem`.
fn with_an_original(
    create: impl Fn(&str) -> Result<Response, BridgeError> + Send + Sync + 'static,
) -> MockBridge {
    MockBridge::new(move |request: &Request| {
        let body = &request.body.as_ref().unwrap()["Body"];
        match request.headers["Action"].as_str() {
            "GetItem" => {
                assert_eq!(body["ItemIds"][0]["Id"], "ORIGINAL");
                Ok(Response::ok(
                    json!({"Body": {"ResponseMessages": {"Items": [
                        {"ResponseClass": "Success", "Items": [{
                            "ItemId": {"Id": "ORIGINAL", "ChangeKey": "CK-now"},
                            "Body": {"BodyType": "HTML", "Value": "<p>Bonjour</p>"},
                            "Attachments": [
                                {"AttachmentId": {"Id": "A1"}, "Name": "report.pdf", "IsInline": false, "Size": 10},
                                {"AttachmentId": {"Id": "A2"}, "Name": "logo.png", "IsInline": true, "Size": 10}
                            ]
                        }]}
                    ]}}}),
                ))
            }
            "CreateItem" => create(body["Items"][0]["__type"].as_str().unwrap()),
            other => panic!("unexpected call to {other}"),
        }
    })
}

#[tokio::test]
async fn a_reply_or_a_forward_is_made_from_its_original() {
    for (kind, item_type, files) in [
        (ComposeKind::Reply, "ReplyToItem:#Exchange", 0),
        (ComposeKind::ReplyAll, "ReplyAllToItem:#Exchange", 0),
        (ComposeKind::Forward, "ForwardItem:#Exchange", 1),
    ] {
        let bridge = Arc::new(with_an_original(|_| {
            Ok(Response::ok(fixture("create-item.json")))
        }));
        let source = OwaSource::new(bridge.clone())
            .allowing(Writes::ALL)
            .threading_replies(true);
        let saved = source.save_draft(&answer_to(kind)).await.unwrap();
        assert!(saved.threaded);
        // A forward takes the files of the original along, not the pictures of its text.
        let carried: Vec<&str> = saved
            .carried
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(carried, ["report.pdf"][..files], "{item_type}");
        assert_eq!(actions(&bridge), ["GetItem", "CreateItem SaveOnly"]);
        let request = &bridge.requests()[1];
        let item = &request.body.as_ref().unwrap()["Body"]["Items"][0];
        assert_eq!(item["__type"], item_type);
        assert_eq!(
            item["ReferenceItemId"]["ChangeKey"], "CK-now",
            "the version the original has now"
        );
    }
}

#[tokio::test]
async fn a_reply_is_a_new_message_until_threading_is_asked_for() {
    let bridge = Arc::new(writable_outlook_web());
    let source = OwaSource::new(bridge.clone()).allowing(Writes::ALL);
    let saved = source
        .save_draft(&answer_to(ComposeKind::Reply))
        .await
        .unwrap();
    assert!(!saved.threaded);
    assert_eq!(actions(&bridge), ["CreateItem SaveOnly"]);

    // Nor does threading open writes by itself.
    let source = OwaSource::new(bridge.clone()).threading_replies(true);
    assert!(
        source
            .save_draft(&answer_to(ComposeKind::Reply))
            .await
            .is_err()
    );
    assert_eq!(bridge.requests().len(), 1, "nothing more was asked");
}

#[tokio::test]
async fn a_reply_refused_for_its_original_is_saved_as_a_new_message() {
    let bridge = Arc::new(with_an_original(|item_type| {
        Ok(Response::ok(if item_type == "Message:#Exchange" {
            fixture("create-item.json")
        } else {
            json!({"Body": {"ResponseMessages": {"Items": [
                {"ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound", "MessageText": "The specified object was not found in the store."}
            ]}}})
        }))
    }));
    let source = OwaSource::new(bridge.clone())
        .allowing(Writes::ALL)
        .threading_replies(true);
    let saved = source
        .save_draft(&answer_to(ComposeKind::Forward))
        .await
        .unwrap();
    assert!(!saved.threaded);
    assert!(saved.carried.is_empty(), "a new message has no file yet");
    assert_eq!(
        actions(&bridge),
        ["GetItem", "CreateItem SaveOnly", "CreateItem SaveOnly"]
    );
}

#[tokio::test]
async fn a_reply_that_may_have_been_created_is_not_also_saved_as_a_new_message() {
    let bridge = Arc::new(with_an_original(|_| {
        Err(BridgeError::Timeout(std::time::Duration::from_secs(30)))
    }));
    let source = OwaSource::new(bridge.clone())
        .allowing(Writes::ALL)
        .threading_replies(true);
    let error = source
        .save_draft(&answer_to(ComposeKind::Reply))
        .await
        .unwrap_err();
    assert!(error.is_transient(), "{error}");
    assert_eq!(actions(&bridge), ["GetItem", "CreateItem SaveOnly"]);
}

#[tokio::test]
async fn a_file_named_like_one_of_the_forwarded_message_is_still_added() {
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.pdf");
    std::fs::write(&report, b"%PDF-1.7 mine").unwrap();
    // The server has the file of the original, then also the one the user added.
    for (on_server, expected) in [
        (1, &["GetItem", "CreateAttachment"][..]),
        (2, &["GetItem"][..]),
    ] {
        let bridge = Arc::new(MockBridge::new(move |request: &Request| {
            let item = match request.headers["Action"].as_str() {
                "GetItem" => {
                    let files = vec![
                        json!({"AttachmentId": {"Id": "A"}, "Name": "report.pdf", "IsInline": false, "Size": 10});
                        on_server
                    ];
                    json!({"ResponseClass": "Success", "Items": [{"Attachments": files}]})
                }
                "CreateAttachment" => json!({"ResponseClass": "Success", "Attachments": []}),
                other => panic!("unexpected call to {other}"),
            };
            Ok(Response::ok(
                json!({"Body": {"ResponseMessages": {"Items": [item]}}}),
            ))
        }));
        let source = OwaSource::new(bridge.clone()).allowing(Writes::ALL);
        let mut message = outgoing(Some("DRAFT"));
        message.attachments = vec![file(&report, "report.pdf")];
        message.carried = vec![CarriedFile {
            name: "report.pdf".into(),
            size: 10,
        }];
        source.attach_files(&message).await.unwrap();
        assert_eq!(actions(&bridge), expected);
    }
}

#[tokio::test]
async fn a_write_outlook_web_refuses_is_an_error_with_its_code() {
    let bridge = Arc::new(MockBridge::new(|_| {
        Ok(Response::ok(
            json!({"Body": {"ResponseMessages": {"Items": [
                {"ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound", "MessageText": "The specified object was not found in the store."}
            ]}}}),
        ))
    }));
    let source = OwaSource::new(bridge).allowing(Writes {
        marks: true,
        moves: true,
        ..Writes::NONE
    });
    let ids = ["GONE".to_owned()];
    for error in [
        source.set_read(&ids, true).await.unwrap_err(),
        source.move_messages(&ids, "FOLDER").await.unwrap_err(),
        source.delete_messages(&ids).await.unwrap_err(),
    ] {
        assert!(
            matches!(&error, SourceError::Refused(text) if text.contains("ErrorItemNotFound")),
            "{error}"
        );
    }
}

#[test]
fn the_app_only_writes_what_was_proven_on_a_real_mailbox() {
    use rustlook_core::owa_source::{PROVEN, proven};
    // Whatever the settings ask for, nothing goes beyond what is proven.
    assert_eq!(proven(Writes::ALL), PROVEN);
    assert_eq!(proven(Writes::NONE), Writes::NONE);
    // Every kind was tried on a real mailbox with its owner (see PLAN.md), except changing
    // the automatic replies, which stays off, and answering an invitation, which the owner
    // of the project allowed before its trial.
    assert_eq!(
        PROVEN,
        Writes {
            replies: false,
            ..Writes::ALL
        }
    );
}

#[tokio::test]
async fn settings_are_read_freely_and_changed_only_when_allowed() {
    use rustlook_core::source::{Area, Key, Settings, Value};
    let bridge = Arc::new(MockBridge::new(|request| {
        Ok(Response::ok(match request.headers["Action"].as_str() {
            "GetMailboxMessageConfiguration" => fixture("settings-mail.json"),
            "GetMailboxAutoReplyConfiguration" => fixture("settings-replies.json"),
            "SetMailboxMessageConfiguration" => json!({"WasSuccessful": true}),
            action => panic!("{action}"),
        }))
    }));
    let source = OwaSource::new(bridge.clone());
    let settings = source.settings(Area::Mail).await.unwrap();
    assert_eq!(settings[&Key::UndoSend], Value::Number(10));

    let changes = Settings::from([(Key::UndoSend, Value::Number(0))]);
    let error = source
        .change_settings(Area::Mail, &changes)
        .await
        .unwrap_err();
    assert!(matches!(error, SourceError::Refused(_)), "{error}");
    assert_eq!(bridge.requests().len(), 1, "nothing was sent");

    // The right to change settings does not cover the automatic replies.
    let source = source.allowing(Writes {
        settings: true,
        ..Writes::NONE
    });
    source.change_settings(Area::Mail, &changes).await.unwrap();
    let reply = Settings::from([(Key::ReplyState, Value::Choice("on"))]);
    assert!(source.change_settings(Area::Replies, &reply).await.is_err());
    let writes = bridge
        .requests()
        .iter()
        .filter(|request| !request.idempotent)
        .count();
    assert_eq!(writes, 1);
}

#[tokio::test]
async fn deleting_what_is_already_deleted_changes_nothing_on_outlook_web() {
    // The fixtures answer the reads; any write would panic the mock.
    let bridge = Arc::new(outlook_web());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let source = Arc::new(OwaSource::new(bridge.clone()).allowing(Writes::ALL));
    let engine = MailEngine::new(store.clone(), source, SyncOptions::default());
    let account = engine.identify().await.unwrap().id;
    engine.sync(account).await.unwrap();
    let inbox = store
        .folder_by_kind(account, FolderKind::Inbox)
        .unwrap()
        .unwrap();
    let deleted = store
        .folder_by_kind(account, FolderKind::Deleted)
        .unwrap()
        .unwrap();
    let message = store.messages_in_folder(inbox.id, 1, 0).unwrap().remove(0);
    // As if it had been deleted earlier: it sits in the deleted items of the cache.
    store.move_messages(&[message.id], deleted.id).unwrap();

    assert_eq!(engine.delete(&[message.id]).unwrap(), 0);
    assert!(
        store.message(message.id).unwrap().is_some(),
        "it is still there"
    );
    assert_eq!(store.pending_outbox_count(account).unwrap(), 0);
    engine.flush_outbox(account).await.unwrap();
}

/// Outlook Web with the invitation of the fixture, which records what it is asked.
fn calendar() -> Arc<MockBridge> {
    Arc::new(MockBridge::new(|request: &Request| {
        Ok(Response::ok(match request.headers["Action"].as_str() {
            "GetItem" => fixture("get-meeting-request.json"),
            "GetCalendarEvent" => fixture("get-calendar-event.json"),
            "RespondToMeetingMessage" => json!({"Body": {
                "ResponseClass": "Success", "ResponseCode": "NoError"
            }}),
            other => panic!("unexpected call to {other}"),
        }))
    }))
}

#[tokio::test]
async fn an_invitation_is_read_into_the_cache_shape() {
    let source = OwaSource::new(calendar());
    let meeting = source.meeting("INVITATION").await.unwrap();
    assert_eq!(meeting.location, "Salle Turing");
    assert_eq!(meeting.organizer.address, "grace.hopper@example.com");
    assert_eq!(meeting.standing, rustlook_store::Standing::Unanswered);
    assert_eq!(meeting.conflicts, ["Point hebdomadaire"]);
    assert!(meeting.can_answer && meeting.can_propose && meeting.can_follow);
    assert!(!meeting.can_remove);
}

#[tokio::test]
async fn an_invitation_is_answered_in_its_current_version_and_only_when_allowed() {
    use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
    let bridge = calendar();
    let reply = MeetingReply {
        comment: "  <b>Plutôt jeudi</b> ? ".into(),
        ..MeetingReply::new(MeetingAnswer::Tentative)
    };
    let source = OwaSource::new(bridge.clone()).allowing(Writes {
        meetings: false,
        ..Writes::ALL
    });
    let error = source
        .answer_meeting("INVITATION", &reply)
        .await
        .unwrap_err();
    assert!(matches!(error, SourceError::Refused(_)), "{error}");
    let error = source.remove_meeting("CANCELLED").await.unwrap_err();
    assert!(matches!(error, SourceError::Refused(_)), "{error}");
    assert!(bridge.requests().is_empty(), "nothing was sent");

    let source = source.allowing(Writes {
        meetings: true,
        ..Writes::NONE
    });
    source.answer_meeting("INVITATION", &reply).await.unwrap();
    assert_eq!(actions(&bridge), ["GetItem", "RespondToMeetingMessage"]);
    let requests = bridge.requests();
    let sent = &requests[1].body.as_ref().unwrap()["Body"];
    assert_eq!(sent["Response"], "Tentative");
    assert_eq!(
        sent["MeetingMessageId"]["ChangeKey"],
        "CwAAABYAAADkkkkkkkkkkkkkkkkkkkkkkkkkkkkk"
    );
    let html = sent["Notes"]["Value"].as_str().unwrap();
    assert!(
        html.contains("&lt;b&gt;Plutôt jeudi&lt;/b&gt; ?"),
        "what was typed is text: {html}"
    );
}

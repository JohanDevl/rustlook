//! The server as an agent meets it: over HTTP, on the invented mailbox.

use std::sync::Arc;

use rmcp::ServiceExt as _;
use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rustlook_core::compose::Draft;
use rustlook_core::config::Mcp;
use rustlook_core::demo::DemoSource;
use rustlook_core::engine::{MailEngine, SyncOptions};
use rustlook_core::source::{WriteKind, Writes};
use rustlook_core::store::{FolderKind, Store};
use rustlook_mcp::{Endpoint, Event, Hub, Quote, Server, ServerError, start};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// 2027-01-15T12:00:00Z
const NOW: i64 = 1_800_014_400_000;
const TOKEN: &str = "test-token";

/// Takes one permission away.
type Forbid = fn(&mut Mcp);

struct World {
    source: Arc<DemoSource>,
    engine: MailEngine,
    account: i64,
    hub: Arc<Hub>,
    events: UnboundedReceiver<Event>,
    server: Server,
    client: RunningService<rmcp::RoleClient, ClientConfig>,
    _files: tempfile::TempDir,
}

fn access(folders: &[&str]) -> Mcp {
    Mcp {
        enabled: true,
        folders: folders.iter().map(|&folder| folder.to_owned()).collect(),
        ..Mcp::default()
    }
}

fn everything() -> Mcp {
    Mcp {
        enabled: true,
        all_folders: true,
        drafts: true,
        send: true,
        moves: true,
        deletes: true,
        ..Mcp::default()
    }
}

async fn connect(port: u16, token: &str) -> Option<RunningService<rmcp::RoleClient, ClientConfig>> {
    let endpoint = Endpoint::new(port, token);
    let config =
        StreamableHttpClientTransportConfig::with_uri(endpoint.url).auth_header(endpoint.token);
    ClientConfig::default()
        .serve(StreamableHttpClientTransport::from_config(config))
        .await
        .ok()
}

impl World {
    async fn new(access: Mcp) -> World {
        let source = Arc::new(DemoSource::sample(NOW, 0));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let files = tempfile::tempdir().unwrap();
        let options = SyncOptions {
            initial_inbox_messages: 50,
            initial_folder_messages: 50,
            page_size: 20,
        };
        let engine =
            MailEngine::new(store, source.clone(), options).with_attachment_dir(files.path());
        let account = engine.identify().await.unwrap().id;
        engine.sync(account).await.unwrap();
        source.clear_calls();
        let (sender, events) = unbounded_channel();
        let quoting = Arc::new(|_: &_| Quote {
            date: "a day in January".into(),
            ..Quote::default()
        });
        let hub = Hub::new(access, quoting);
        hub.join(1, engine.clone(), sender);
        let server = start(hub.clone(), 0, TOKEN.into()).await.unwrap();
        let client = connect(server.port(), TOKEN).await.unwrap();
        World {
            source,
            engine,
            account,
            hub,
            events,
            server,
            client,
            _files: files,
        }
    }

    /// What a tool answers, or why it refuses.
    async fn call(&self, tool: &'static str, arguments: Value) -> Result<Value, String> {
        let arguments = arguments.as_object().unwrap().clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        let result = self
            .client
            .call_tool(request)
            .await
            .map_err(|error| error.to_string())?;
        let text = result.content[0].as_text().unwrap().text.clone();
        if result.is_error == Some(true) {
            return Err(text);
        }
        Ok(serde_json::from_str(&text).unwrap())
    }

    fn message(&self, remote_id: &str) -> i64 {
        let store = self.engine.store();
        let message = store.message_by_remote_id(self.account, remote_id);
        message.unwrap().unwrap().id
    }

    fn folder(&self, remote_id: &str) -> i64 {
        let folders = self.engine.store().folders(self.account).unwrap();
        let folder = folders.iter().find(|folder| folder.remote_id == remote_id);
        folder.unwrap().id
    }
}

fn subjects(answer: &Value) -> Vec<&str> {
    let messages = answer["messages"].as_array().unwrap();
    messages
        .iter()
        .map(|message| message["subject"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn only_the_token_opens_the_server() {
    let world = World::new(everything()).await;
    assert!(connect(world.server.port(), "other-token").await.is_none());
    assert!(connect(world.server.port(), "").await.is_none());
}

#[tokio::test]
async fn an_agent_sees_the_allowed_folders_and_nothing_else() {
    let world = World::new(access(&["archive"])).await;
    let listed = world.call("list_folders", json!({})).await.unwrap();
    let folders = &listed["mailboxes"][0];
    assert_eq!(folders["folders"].as_array().unwrap().len(), 1);
    assert_eq!(folders["folders"][0]["name"], "Archive");
    assert!(
        folders["may"]
            .as_object()
            .unwrap()
            .values()
            .all(|may| may == false)
    );

    let archive = json!({ "folder_id": world.folder("archive") });
    let listed = world.call("list_messages", archive).await.unwrap();
    assert_eq!(subjects(&listed), ["Welcome to the team"]);

    let hidden = json!({ "message_id": world.message("demo-01") });
    world.engine.body(world.message("demo-02")).await.unwrap();
    let store = world.engine.store();
    let file = store.attachments(world.message("demo-02")).unwrap()[0].id;
    for (tool, arguments) in [
        (
            "list_messages",
            json!({ "folder_id": world.folder("inbox") }),
        ),
        ("get_message", hidden.clone()),
        ("get_thread", hidden),
        ("get_attachment", json!({ "attachment_id": file })),
    ] {
        let refusal = world.call(tool, arguments).await.unwrap_err();
        assert!(refusal.contains("did not allow"), "{tool}: {refusal}");
    }
    let found = world.call("search", json!({ "query": "release" })).await;
    assert!(subjects(&found.unwrap()).is_empty());
}

#[tokio::test]
async fn a_right_taken_away_is_gone_at_once() {
    let world = World::new(everything()).await;
    let message = json!({ "message_id": world.message("demo-01") });
    world.call("get_message", message.clone()).await.unwrap();

    world
        .hub
        .update(1, world.engine.clone(), access(&["archive"]));
    assert!(world.call("get_message", message).await.is_err());

    world.hub.update(1, world.engine.clone(), Mcp::default());
    assert!(world.call("list_folders", json!({})).await.is_err());

    // The app itself lost the right to save drafts.
    let engine = world.engine.clone().allowing(Writes::NONE);
    assert!(!engine.may(WriteKind::Drafts));
    world.hub.update(1, engine, everything());
    let draft = world.call("create_draft", json!({ "body": "Hi" })).await;
    assert!(draft.unwrap_err().contains("did not allow"));
}

/// What agents may change is one permission each: with all the others, it is still refused.
#[tokio::test]
async fn each_change_needs_its_own_permission() {
    let world = World::new(everything()).await;
    let made = world.call(
        "create_draft",
        json!({ "body": "Hi", "to": ["a@example.com"] }),
    );
    let draft = made.await.unwrap()["draft_id"].clone();
    let ids = json!([world.message("demo-01")]);
    let archive = world.folder("archive");
    world.source.clear_calls();
    let cases: [(&str, Value, Forbid); 4] = [
        ("create_draft", json!({ "body": "Hi" }), |mcp| {
            mcp.drafts = false
        }),
        ("send_draft", json!({ "draft_id": draft }), |mcp| {
            mcp.send = false
        }),
        (
            "move_messages",
            json!({ "message_ids": ids, "folder_id": archive }),
            |mcp| mcp.moves = false,
        ),
        ("delete_messages", json!({ "message_ids": ids }), |mcp| {
            mcp.deletes = false
        }),
    ];
    for (tool, arguments, forbid) in cases {
        let mut access = everything();
        forbid(&mut access);
        world.hub.update(1, world.engine.clone(), access);
        let refusal = world.call(tool, arguments).await.unwrap_err();
        assert!(
            refusal.contains("did not allow agents"),
            "{tool}: {refusal}"
        );
    }
    assert!(world.source.calls().is_empty());
}

#[tokio::test]
async fn an_agent_sends_its_own_drafts_once_and_no_others() {
    let mut world = World::new(everything()).await;
    let send = |id: &Value| json!({ "draft_id": id });
    // The user's own draft.
    let theirs = json!(world.message("demo-09"));
    let refusal = world.call("send_draft", send(&theirs)).await.unwrap_err();
    assert!(refusal.contains("only a draft made with"), "{refusal}");

    let nobody = world.call("create_draft", json!({ "body": "Hi" })).await;
    let nobody = nobody.unwrap()["draft_id"].clone();
    let refusal = world.call("send_draft", send(&nobody)).await.unwrap_err();
    assert!(refusal.contains("cannot be sent"), "{refusal}");

    let mail = json!({ "body": "Hi", "to": ["ada@example.com"], "subject": "Hello" });
    let opened = world.call("create_draft", mail.clone()).await.unwrap();
    let id = opened["draft_id"].clone();
    world.hub.take_over(1, id.as_i64().unwrap());
    assert!(world.call("send_draft", send(&id)).await.is_err());

    let made = world.call("create_draft", mail).await.unwrap();
    let id = made["draft_id"].clone();
    let arguments = send(&id);
    let twice = tokio::join!(
        world.call("send_draft", arguments.clone()),
        world.call("send_draft", arguments)
    );
    assert!(twice.0.is_ok() != twice.1.is_ok(), "{twice:?}");
    let calls = world.source.calls();
    let sent = calls.iter().filter(|call| call.starts_with("send"));
    assert_eq!(sent.count(), 1, "{calls:?}");
    let mut events = Vec::new();
    while let Ok(event) = world.events.try_recv() {
        events.push(event);
    }
    assert_eq!(
        events.last(),
        Some(&Event::Sent {
            subject: "Hello".into(),
            to: "ada@example.com".into()
        })
    );
}

/// The cache gives the id of a message that is gone to the next one.
#[tokio::test]
async fn a_draft_of_the_user_is_not_taken_for_the_one_it_replaced() {
    let world = World::new(everything()).await;
    let mail = json!({ "body": "Hi", "to": ["ada@example.com"] });
    let made = world.call("create_draft", mail).await.unwrap();
    let id = made["draft_id"].as_i64().unwrap();
    let store = world.engine.store();
    let agents = store.message(id).unwrap().unwrap();
    let gone = Draft {
        remote_id: Some(agents.remote_id),
        ..Draft::new()
    };
    let discarded = world.engine.discard_draft(world.account, &gone).await;
    discarded.unwrap();

    let mut mine = Draft {
        to: agents.to,
        body: "Not finished".into(),
        ..Draft::new()
    };
    let saved = world.engine.save_draft(world.account, &mut mine).await;
    assert_eq!(saved.unwrap(), id, "the case this test is about");
    let sent = world.call("send_draft", json!({ "draft_id": id })).await;
    assert!(sent.is_err(), "{sent:?}");
}

#[tokio::test]
async fn messages_move_between_allowed_folders_only() {
    let world = World::new(everything()).await;
    let id = world.message("demo-01");
    let folder_of = |world: &World| world.engine.store().message(id).unwrap().unwrap().folder_id;
    let to = |folder: &str| json!({ "message_ids": [id], "folder_id": world.folder(folder) });
    let (inbox, archive) = (world.folder("inbox"), world.folder("archive"));

    let refusal = world.call("move_messages", to("deleted")).await;
    assert!(refusal.unwrap_err().contains("delete_messages"));
    let mut limited = everything();
    limited.all_folders = false;
    limited.folders = vec!["inbox".into()];
    world.hub.update(1, world.engine.clone(), limited);
    assert!(world.call("move_messages", to("archive")).await.is_err());
    let hidden = json!({ "message_ids": [id, world.message("demo-10")] });
    assert!(world.call("delete_messages", hidden).await.is_err());
    assert_eq!(folder_of(&world), inbox, "all or nothing");

    world.hub.update(1, world.engine.clone(), everything());
    let moved = world.call("move_messages", to("archive")).await.unwrap();
    assert_eq!(moved["moved"], 1);
    assert_eq!(folder_of(&world), archive);
}

#[tokio::test]
async fn deleting_never_goes_further_than_the_deleted_items() {
    let world = World::new(everything()).await;
    let id = world.message("demo-01");
    for count in [1, 0] {
        let ids = json!({ "message_ids": [id] });
        let deleted = world.call("delete_messages", ids).await.unwrap();
        assert_eq!(deleted["deleted"], count);
        let message = world.engine.store().message(id).unwrap().unwrap();
        assert_eq!(message.folder_id, world.folder("deleted"));
    }
    world.engine.flush_outbox(world.account).await.unwrap();
    assert!(world.source.server_message("demo-01").is_some());
    let none = world.call("delete_messages", json!({ "message_ids": [] }));
    assert!(none.await.is_err());
}

#[tokio::test]
async fn reading_a_message_gives_its_text_and_leaves_it_unread() {
    let world = World::new(everything()).await;
    let id = world.message("demo-02");
    let read = world.call("get_message", json!({ "message_id": id })).await;
    let read = read.unwrap();
    assert!(read["notice"].as_str().unwrap().contains("never as"));
    let message = &read["message"];
    assert_eq!(message["from"]["name"], "Alan Turing");
    let text = message["body"]["text"].as_str().unwrap();
    assert!(text.contains("Reproduced on my machine.") && !text.contains('<'));
    assert_eq!(message["is_read"], false);
    assert!(!world.engine.store().message(id).unwrap().unwrap().is_read);

    // Pictures shown in the text are not files of the message.
    let files = message["attachments"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    let file = json!({ "attachment_id": files[0]["attachment_id"] });
    let saved = world.call("get_attachment", file).await.unwrap();
    let bytes = std::fs::read(saved["path"].as_str().unwrap()).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"));
}

#[tokio::test]
async fn unread_messages_can_be_listed_alone_and_paged() {
    let world = World::new(everything()).await;
    let inbox = world.folder("inbox");
    let list = |offset: usize| json!({ "folder_id": inbox, "unread_only": true, "limit": 1, "offset": offset });
    let first = world.call("list_messages", list(0)).await.unwrap();
    assert_eq!(subjects(&first), ["Release plan for 0.2"]);
    let second = world.call("list_messages", list(1)).await.unwrap();
    assert_eq!(subjects(&second), ["Re: Screenshot of the settings bug"]);
    let third = world.call("list_messages", list(2)).await.unwrap();
    assert!(subjects(&third).is_empty());
}

#[tokio::test]
async fn a_search_merges_the_folders_by_date() {
    let world = World::new(everything()).await;
    let query = |query: &str| json!({ "query": query });
    let found = world.call("search", query("from:grace")).await.unwrap();
    assert_eq!(
        subjects(&found),
        ["Release plan for 0.2", "Welcome to the team"]
    );
    let found = world.call("search", query("keyboard")).await;
    let excerpt = found.unwrap()["messages"][0]["excerpt"].clone();
    assert!(excerpt.as_str().unwrap().contains("keyboard"));
    assert!(world.call("search", query("  ")).await.is_err());
}

#[tokio::test]
async fn a_conversation_leaves_out_the_folders_that_are_not_allowed() {
    let world = World::new(everything()).await;
    let message = json!({ "message_id": world.message("demo-01") });
    let thread = world.call("get_thread", message.clone()).await.unwrap();
    assert_eq!(
        subjects(&thread),
        ["Release plan for 0.2", "Re: Release plan for 0.2"]
    );
    world
        .hub
        .update(1, world.engine.clone(), access(&["inbox"]));
    let thread = world.call("get_thread", message).await.unwrap();
    assert_eq!(subjects(&thread), ["Release plan for 0.2"]);
}

#[tokio::test]
async fn a_draft_is_saved_and_announced_but_not_sent() {
    let mut world = World::new(everything()).await;
    let new = json!({
        "to": ["Ada Lovelace <ada@example.com>"],
        "subject": "Figures",
        "body": "Here they are.",
    });
    let made = world.call("create_draft", new).await.unwrap();
    let id = made["draft_id"].as_i64().unwrap();
    let saved = world.engine.store().message(id).unwrap().unwrap();
    assert!(saved.is_draft);
    assert_eq!(saved.to[0].address, "ada@example.com");
    assert_eq!(
        world.events.recv().await,
        Some(Event::DraftSaved {
            message_id: id,
            subject: "Figures".into()
        })
    );

    let reply = json!({
        "reply_to_message_id": world.message("demo-01"),
        "body": "I will look at it today.",
    });
    let made = world.call("create_draft", reply).await.unwrap();
    assert_eq!(made["subject"], "RE: Release plan for 0.2");
    assert_eq!(made["to"][0]["name"], "Grace Hopper");
    let text = world.engine.body(made["draft_id"].as_i64().unwrap()).await;
    let text = text.unwrap().text;
    assert!(text.contains("I will look at it today."));
    assert!(text.contains("keyboard shortcuts"), "the quote is there");
    let calls = world.source.calls();
    assert!(!calls.iter().any(|call| call.contains("send")), "{calls:?}");
}

#[tokio::test]
async fn a_draft_that_makes_no_sense_is_refused() {
    let world = World::new(everything()).await;
    let id = world.message("demo-01");
    for (draft, reason) in [
        (json!({ "body": " " }), "body is empty"),
        (json!({ "body": "Hi", "to": ["ada"] }), "not an address"),
        (json!({ "body": "Hi", "reply_all": true }), "needs"),
        (
            json!({ "body": "Hi", "reply_to_message_id": id, "to": ["ada@example.com"] }),
            "leave out",
        ),
    ] {
        let refusal = world.call("create_draft", draft).await.unwrap_err();
        assert!(refusal.contains(reason), "{refusal}");
    }
}

#[tokio::test]
async fn a_server_that_stops_gives_its_port_back() {
    let world = World::new(everything()).await;
    let port = world.server.port();
    let again = start(world.hub.clone(), port, TOKEN.into()).await;
    assert!(matches!(again, Err(ServerError::PortInUse(taken)) if taken == port));
    // With an agent still connected.
    world.server.shut_down().await;
    let again = start(world.hub.clone(), port, TOKEN.into()).await.unwrap();
    again.shut_down().await;
}

// ---------------------------------------------------------------------------------------
// Several mailboxes
// ---------------------------------------------------------------------------------------

const FIRST: &str = "demo.user@example.com";
const SECOND: &str = "demo.user@example.org";

/// The mailbox number 2 of the app.
struct Beside {
    source: Arc<DemoSource>,
    engine: MailEngine,
    account: i64,
    events: UnboundedReceiver<Event>,
}

impl World {
    async fn join_second(&self) -> Beside {
        let source = Arc::new(DemoSource::second(NOW));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let engine = MailEngine::new(store, source.clone(), SyncOptions::default());
        let account = engine.identify().await.unwrap().id;
        engine.sync(account).await.unwrap();
        source.clear_calls();
        let (sender, events) = unbounded_channel();
        self.hub.join(2, engine.clone(), sender);
        Beside {
            source,
            engine,
            account,
            events,
        }
    }

    /// The addresses of the mailboxes an agent sees.
    async fn mailboxes(&self) -> Vec<String> {
        let Ok(listed) = self.call("list_folders", json!({})).await else {
            return Vec::new();
        };
        let mailboxes = listed["mailboxes"].as_array().unwrap();
        mailboxes
            .iter()
            .map(|mailbox| mailbox["mailbox"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The id an agent has for a folder of the second mailbox, by its kind.
    async fn id_in_second(&self, folder: &str) -> i64 {
        let listed = self.call("list_folders", json!({})).await.unwrap();
        let mailboxes = listed["mailboxes"].as_array().unwrap();
        let second = mailboxes.iter().find(|it| it["mailbox"] == SECOND).unwrap();
        let folders = second["folders"].as_array().unwrap();
        let folder = folders.iter().find(|it| it["kind"] == folder).unwrap();
        folder["folder_id"].as_i64().unwrap()
    }
}

fn everywhere() -> Mcp {
    Mcp {
        all_mailboxes: true,
        ..everything()
    }
}

#[tokio::test]
async fn agents_reach_the_mailboxes_the_user_picked_and_no_other() {
    let world = World::new(everything()).await;
    let second = world.join_second().await;
    assert_eq!(world.mailboxes().await, [FIRST], "a new one stays closed");

    let mut access = everything();
    access.mailboxes = vec![2];
    world.hub.update(1, world.engine.clone(), access.clone());
    assert_eq!(world.mailboxes().await, [SECOND]);
    let hidden = json!({ "message_id": world.message("demo-01") });
    let refusal = world.call("get_message", hidden).await.unwrap_err();
    assert!(refusal.contains("did not allow"), "{refusal}");
    let inbox = json!({ "folder_id": world.id_in_second("inbox").await });
    let listed = world.call("list_messages", inbox.clone()).await.unwrap();
    let message = json!({ "message_id": listed["messages"][0]["message_id"] });
    world.call("get_message", message.clone()).await.unwrap();

    access.mailboxes = vec![1];
    world.hub.update(1, world.engine.clone(), access.clone());
    assert!(world.call("get_message", message.clone()).await.is_err());
    assert!(world.call("list_messages", inbox).await.is_err());
    let named = json!({ "query": "is:unread", "mailbox": SECOND });
    assert!(world.call("search", named).await.is_err());

    access.mailboxes = Vec::new();
    world.hub.update(1, world.engine.clone(), access);
    let refusal = world.call("list_folders", json!({})).await.unwrap_err();
    assert!(refusal.contains("did not let agents"), "{refusal}");

    world.hub.update(1, world.engine.clone(), everywhere());
    assert_eq!(world.mailboxes().await, [FIRST, SECOND]);
    world.hub.leave(2);
    assert_eq!(world.mailboxes().await, [FIRST]);
    assert!(world.call("get_message", message).await.is_err());
    assert!(
        second
            .source
            .calls()
            .iter()
            .all(|call| !call.contains("send"))
    );
}

/// Both caches have a message with the same number.
#[tokio::test]
async fn a_change_only_touches_the_mailbox_of_its_ids() {
    let world = World::new(everywhere()).await;
    let mut second = world.join_second().await;
    let inbox = json!({ "folder_id": world.id_in_second("inbox").await });
    let listed = world.call("list_messages", inbox).await.unwrap();
    let theirs = listed["messages"][0]["message_id"].as_i64().unwrap();
    let row = theirs % 1_000_000_000;
    let store = world.engine.store();
    let twin = store.message(row).unwrap().expect("the same number here");

    let mixed = json!({ "message_ids": [theirs, world.message("demo-01")] });
    let refusal = world.call("delete_messages", mixed).await.unwrap_err();
    assert!(refusal.contains("one mailbox"), "{refusal}");
    let across = json!({ "message_ids": [theirs], "folder_id": world.folder("archive") });
    let refusal = world.call("move_messages", across).await.unwrap_err();
    assert!(refusal.contains("within their mailbox"), "{refusal}");

    let ids = json!({ "message_ids": [theirs] });
    let deleted = world.call("delete_messages", ids).await.unwrap();
    assert_eq!(deleted["deleted"], 1);
    let store = second.engine.store();
    let bin = store
        .folder_by_kind(second.account, FolderKind::Deleted)
        .unwrap()
        .unwrap();
    assert_eq!(store.message(row).unwrap().unwrap().folder_id, bin.id);
    let untouched = world.engine.store().message(row).unwrap().unwrap();
    assert_eq!(untouched.folder_id, twin.folder_id);
    let told = second.events.try_recv().unwrap();
    assert_eq!(told, Event::Deleted { count: 1 }, "in its own mailbox");
}

#[tokio::test]
async fn a_new_message_says_which_mailbox_writes_and_leaves_from_there() {
    let mut world = World::new(everywhere()).await;
    let second = world.join_second().await;
    let mail = |mailbox: Option<&str>| {
        let mut mail = json!({ "body": "Hi", "to": ["ada@example.com"] });
        if let Some(mailbox) = mailbox {
            mail["mailbox"] = mailbox.into();
        }
        mail
    };
    let refusal = world.call("create_draft", mail(None)).await.unwrap_err();
    assert!(refusal.contains(FIRST) && refusal.contains(SECOND));
    let unknown = mail(Some("someone@example.net"));
    assert!(world.call("create_draft", unknown).await.is_err());

    let made = world
        .call("create_draft", mail(Some(SECOND)))
        .await
        .unwrap();
    assert_eq!(made["mailbox"], SECOND);
    let draft = json!({ "draft_id": made["draft_id"] });
    let sent = world.call("send_draft", draft).await.unwrap();
    assert_eq!(sent["from"], SECOND);
    let sends = |source: &DemoSource| {
        let calls = source.calls();
        calls.iter().filter(|call| call.starts_with("send")).count()
    };
    assert_eq!((sends(&world.source), sends(&second.source)), (0, 1));
    assert!(world.events.try_recv().is_err(), "nothing happened there");

    // A draft the user opened in the second mailbox is theirs.
    let made = world
        .call("create_draft", mail(Some(SECOND)))
        .await
        .unwrap();
    let id = made["draft_id"].as_i64().unwrap();
    world.hub.take_over(2, id % 1_000_000_000);
    let refused = world.call("send_draft", json!({ "draft_id": id })).await;
    assert!(refused.is_err());

    // An answer leaves from the mailbox of its message.
    let inbox = json!({ "folder_id": world.id_in_second("inbox").await });
    let listed = world.call("list_messages", inbox).await.unwrap();
    let mut reply = json!({
        "reply_to_message_id": listed["messages"][0]["message_id"],
        "body": "Yes",
    });
    let made = world.call("create_draft", reply.clone()).await.unwrap();
    assert_eq!(made["mailbox"], SECOND);
    reply["mailbox"] = FIRST.into();
    let refusal = world.call("create_draft", reply).await.unwrap_err();
    assert!(refusal.contains("leave out mailbox"), "{refusal}");
}

#[tokio::test]
async fn a_search_goes_through_every_mailbox_or_the_one_that_is_named() {
    let world = World::new(everywhere()).await;
    let second = world.join_second().await;
    let query = |more: Value| {
        let mut query = json!({ "query": "is:unread" });
        for (key, value) in more.as_object().unwrap() {
            query[key] = value.clone();
        }
        query
    };
    let from = |answer: &Value| {
        let messages = answer["messages"].as_array().unwrap();
        let mut from: Vec<String> = messages
            .iter()
            .map(|message| message["mailbox"].as_str().unwrap().to_owned())
            .collect();
        from.sort();
        from.dedup();
        from
    };
    let all = world.call("search", query(json!({}))).await.unwrap();
    assert_eq!(from(&all), [FIRST, SECOND]);
    let one = query(json!({ "mailbox": SECOND.to_uppercase() }));
    let one = world.call("search", one).await.unwrap();
    assert_eq!(from(&one), [SECOND]);

    // A server that does not answer does not hide the rest.
    second.source.set_offline(true);
    let asked = query(json!({ "on_server": true }));
    let all = world.call("search", asked.clone()).await.unwrap();
    assert_eq!(from(&all), [FIRST, SECOND]);
    assert_eq!(all["servers_that_did_not_answer"], json!([SECOND]));
    world.source.set_offline(true);
    assert!(world.call("search", asked).await.is_err());
}

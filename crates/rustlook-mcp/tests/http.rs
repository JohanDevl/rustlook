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
use rustlook_core::store::Store;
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
        let hub = Hub::new(engine.clone(), access, quoting, sender);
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
    let folders = world.call("list_folders", json!({})).await.unwrap();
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

    world.hub.update(world.engine.clone(), access(&["archive"]));
    assert!(world.call("get_message", message).await.is_err());

    world.hub.update(world.engine.clone(), Mcp::default());
    assert!(world.call("list_folders", json!({})).await.is_err());

    // The app itself lost the right to save drafts.
    let engine = world.engine.clone().allowing(Writes::NONE);
    assert!(!engine.may(WriteKind::Drafts));
    world.hub.update(engine, everything());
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
        world.hub.update(world.engine.clone(), access);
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
    world.hub.take_over(id.as_i64().unwrap());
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
    world.hub.update(world.engine.clone(), limited);
    assert!(world.call("move_messages", to("archive")).await.is_err());
    let hidden = json!({ "message_ids": [id, world.message("demo-10")] });
    assert!(world.call("delete_messages", hidden).await.is_err());
    assert_eq!(folder_of(&world), inbox, "all or nothing");

    world.hub.update(world.engine.clone(), everything());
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
    world.hub.update(world.engine.clone(), access(&["inbox"]));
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

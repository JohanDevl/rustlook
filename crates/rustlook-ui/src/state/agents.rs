//! AI agents: the MCP server Rustlook hosts for them, the settings of those of this computer,
//! and the replies they write.
//!
//! All of it runs on the tokio runtime, whatever the mailbox does.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::{Context, Task};
use jiff::tz::TimeZone;
use rustlook_core::compose::{Draft, QuoteLabels};
use rustlook_core::config::Mcp;
use rustlook_core::paths::FIRST_MAILBOX;
use rustlook_core::store::Message;
use rustlook_mcp::install::{Client, Installed, Setup};
use rustlook_mcp::writer::{self, Agent, Found, Stop};
use rustlook_mcp::{Endpoint, Event, Hub, Machine, Quote, Server, ServerError, TokenFile};
use tokio::sync::mpsc::unbounded_channel;

use super::{AppState, StateEvent, runtime};
use crate::dates;
use crate::i18n::{Text, language, t};

/// How long after the last change of the port the server moves there: a number is typed one
/// digit at a time.
const PORT_DELAY: Duration = Duration::from_millis(800);
/// How long the app waits for its agents when it quits.
const FAREWELL: Duration = Duration::from_secs(3);

/// Where the MCP server stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Off,
    Starting,
    Running(Endpoint),
    PortInUse(u16),
    Failed(String),
}

/// What an agent is asked to write.
pub struct Ask {
    pub found: Found,
    pub message_id: i64,
    /// Whether the reply goes to everyone on the message.
    pub all: bool,
    /// What the user wants it to say. May be empty.
    pub wishes: String,
}

/// The reply an agent was asked for. There is one at a time.
pub enum AgentReply {
    Writing {
        agent: Agent,
        stop: Stop,
        /// Set once the agent has ended.
        ended: Stop,
    },
    /// Written, and not opened yet.
    Written {
        agent: Agent,
        message_id: i64,
        all: bool,
        text: String,
    },
}

pub(super) struct Agents {
    /// The number of this mailbox. The first one runs the server, for all of them.
    number: u32,
    machine: Machine,
    /// Where the token is, and the empty folder agents work in.
    folder: PathBuf,
    /// What the server knows of the mailboxes: the same for all of them.
    hub: Arc<Hub>,
    /// The server that runs. Its changes take the lock in turn.
    server: Arc<tokio::sync::Mutex<Option<Server>>>,
    /// The number of the last change asked for: an older one that still waits gives up.
    turn: Arc<AtomicU64>,
    status: ServerStatus,
    clients: Vec<(Client, Setup)>,
    /// Why the settings of an agent could not be changed.
    problem: Option<String>,
    reply: Option<AgentReply>,
    /// What agents did and no window has told yet: there may be none.
    news: Vec<Event>,
    _events: Task<()>,
}

impl Agents {
    /// The user goes on with a draft: an agent may no longer send it.
    pub(super) fn take_over(&self, draft_id: i64) {
        self.hub.take_over(self.number, draft_id);
    }

    /// Keeps `event` until a window tells it. Moves to one folder, and deletions, add up.
    fn remember(&mut self, event: Event) {
        for known in &mut self.news {
            match (known, &event) {
                (
                    Event::Moved { count, folder_id },
                    Event::Moved {
                        count: more,
                        folder_id: same,
                    },
                ) if folder_id == same => {
                    *count += more;
                    return;
                }
                (Event::Deleted { count }, Event::Deleted { count: more }) => {
                    *count += more;
                    return;
                }
                _ => {}
            }
        }
        self.news.push(event);
    }
}

/// Why the server is set up again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reason {
    Switch,
    Port,
    Token,
}

/// The words above the quoted `message`, in the language of the window.
pub fn quote(message: &Message) -> Quote {
    Quote {
        labels: QuoteLabels {
            from: t(Text::From).into(),
            sent: t(Text::Sent).into(),
            to: t(Text::To).into(),
            cc: t(Text::Cc).into(),
            subject: t(Text::Subject).into(),
            forwarded: t(Text::ForwardedMessage).into(),
        },
        date: dates::long(
            message.sent_at.or(message.received_at),
            &TimeZone::system(),
            language(),
        ),
    }
}

impl AppState {
    /// The first mailbox, with the agents of `machine`. What Rustlook keeps for them is in
    /// `folder`. The server starts when the settings say so.
    pub fn with_agents(
        mut self,
        machine: Machine,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let hub = Hub::new(self.config.mcp.clone(), Arc::new(quote));
        self.join_agents(FIRST_MAILBOX, hub, machine, folder, cx);
        if self.config.mcp.enabled {
            self.serve(Reason::Switch, cx);
        }
        self
    }

    /// The mailbox `number`, beside the first one: `hub` is the one of that mailbox, whose
    /// server works on this one too once the user allows it.
    pub fn with_agents_beside(
        mut self,
        number: u32,
        hub: Arc<Hub>,
        machine: Machine,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        self.join_agents(number, hub, machine, folder, cx);
        self
    }

    fn join_agents(
        &mut self,
        number: u32,
        hub: Arc<Hub>,
        machine: Machine,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let (sender, mut events) = unbounded_channel();
        hub.join(number, self.engine.clone(), sender);
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this
                    .update(cx, |state, cx| state.agent_acted(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.agents = Some(Agents {
            number,
            machine,
            folder,
            hub,
            server: Arc::default(),
            turn: Arc::default(),
            status: ServerStatus::Off,
            clients: Vec::new(),
            problem: None,
            reply: None,
            news: Vec::new(),
            _events: events,
        });
    }

    /// Whether this mailbox can be worked on with agents. The demo cannot.
    pub fn has_agents(&self) -> bool {
        self.agents.is_some()
    }

    /// What the server for agents knows of the mailboxes, for one more to join.
    pub fn agent_hub(&self) -> Option<Arc<Hub>> {
        self.agents.as_ref().map(|agents| agents.hub.clone())
    }

    // -----------------------------------------------------------------------------------
    // The server
    // -----------------------------------------------------------------------------------

    pub fn server_status(&self) -> &ServerStatus {
        self.agents
            .as_ref()
            .map_or(&ServerStatus::Off, |agents| &agents.status)
    }

    /// Changes what agents may do. It applies to the next thing they ask for, those already
    /// connected included.
    pub fn change_agent_access(&mut self, change: impl FnOnce(&mut Mcp), cx: &mut Context<Self>) {
        let before = self.config.mcp.clone();
        self.change_config(|config| change(&mut config.mcp), cx);
        self.share_rights();
        let now = &self.config.mcp;
        if now.enabled != before.enabled {
            self.serve(Reason::Switch, cx);
        } else if now.port != before.port && now.enabled {
            self.serve(Reason::Port, cx);
        }
    }

    /// Hands the server the rights the app has now.
    pub(super) fn share_rights(&self) {
        if let Some(agents) = &self.agents {
            agents
                .hub
                .update(agents.number, self.engine.clone(), self.config.mcp.clone());
        }
    }

    /// Locks out the agents set up so far, with another token.
    pub fn renew_agent_token(&mut self, cx: &mut Context<Self>) {
        self.serve(Reason::Token, cx);
    }

    /// Starts, moves or stops the server, as the settings say now. Only the first mailbox does.
    fn serve(&mut self, reason: Reason, cx: &mut Context<Self>) {
        let (enabled, port) = (self.config.mcp.enabled, self.config.mcp.port);
        let Some(agents) = self.agents.as_mut().filter(|it| it.number == FIRST_MAILBOX) else {
            return;
        };
        agents.status = if enabled {
            ServerStatus::Starting
        } else {
            ServerStatus::Off
        };
        let turn = agents.turn.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = agents.turn.clone();
        let (server, hub) = (agents.server.clone(), agents.hub.clone());
        let token = TokenFile::in_folder(&agents.folder);
        let work = runtime().spawn(async move {
            if reason == Reason::Port {
                tokio::time::sleep(PORT_DELAY).await;
            }
            let mut running = server.lock().await;
            let renewed = (reason == Reason::Token).then(|| token.renew());
            if latest.load(Ordering::SeqCst) != turn {
                return None;
            }
            if let Some(server) = running.take() {
                server.shut_down().await;
            }
            if !enabled {
                return Some(Ok(None));
            }
            let token = match renewed.unwrap_or_else(|| token.load_or_create()) {
                Ok(token) => token,
                Err(error) => return Some(Err(ServerError::Token(error))),
            };
            Some(match rustlook_mcp::start(hub, port, token.clone()).await {
                Ok(server) => {
                    let endpoint = Endpoint::new(server.port(), token);
                    *running = Some(server);
                    Ok(Some(endpoint))
                }
                Err(error) => Err(error),
            })
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(outcome)) = work.await else {
                return;
            };
            _ = this.update(cx, |state, cx| {
                let Some(agents) = &mut state.agents else {
                    return;
                };
                if agents.turn.load(Ordering::SeqCst) != turn {
                    return;
                }
                agents.status = match outcome {
                    Ok(None) => ServerStatus::Off,
                    Ok(Some(endpoint)) => ServerStatus::Running(endpoint),
                    Err(ServerError::PortInUse(port)) => ServerStatus::PortInUse(port),
                    Err(error) => {
                        tracing::warn!(%error, "the MCP server did not start");
                        ServerStatus::Failed(error.to_string())
                    }
                };
                state.look_at_clients(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// An agent changed something in the cache, through the server.
    fn agent_acted(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::DraftSaved { .. } | Event::Sent { .. } => self.drafts_changed(cx),
            Event::Moved { .. } | Event::Deleted { .. } => {
                self.reload(cx);
                self.flush(cx);
            }
        }
        if let Some(agents) = &mut self.agents {
            agents.remember(event);
        }
        cx.emit(StateEvent::AgentActed);
    }

    /// What agents did since the last call, for the window to tell.
    pub fn take_agent_news(&mut self) -> Vec<Event> {
        self.agents
            .as_mut()
            .map(|agents| std::mem::take(&mut agents.news))
            .unwrap_or_default()
    }

    /// Stops the server and the agent that writes, waiting for both. For the moment the app
    /// quits.
    pub(super) fn stop_agents(&mut self) {
        let Some(agents) = self.agents.take() else {
            return;
        };
        agents.hub.leave(agents.number);
        // What still waits for its turn finds that it is too late.
        agents.turn.fetch_add(1, Ordering::SeqCst);
        runtime().block_on(async {
            _ = tokio::time::timeout(FAREWELL, async {
                if let Some(AgentReply::Writing { stop, ended, .. }) = &agents.reply {
                    stop.cancel();
                    ended.cancelled().await;
                }
                if let Some(server) = agents.server.lock().await.take() {
                    server.shut_down().await;
                }
            })
            .await;
        });
    }

    // -----------------------------------------------------------------------------------
    // The settings of the agents of this computer
    // -----------------------------------------------------------------------------------

    /// The programs that can use the server, and where each stands with it.
    pub fn agent_clients(&self) -> &[(Client, Setup)] {
        self.agents.as_ref().map_or(&[], |agents| &agents.clients)
    }

    /// Why the last change of the settings of an agent failed.
    pub fn agent_client_problem(&self) -> Option<&str> {
        self.agents.as_ref()?.problem.as_deref()
    }

    /// Reads again how the programs of this computer are set up.
    pub fn look_at_clients(&mut self, cx: &mut Context<Self>) {
        if let Some(agents) = &mut self.agents {
            // Without a server, any address does: only whether it is there matters.
            let endpoint = match &agents.status {
                ServerStatus::Running(endpoint) => endpoint.clone(),
                _ => Endpoint::new(0, ""),
            };
            agents.clients = Client::ALL
                .iter()
                .map(|client| (*client, client.setup(&endpoint, &agents.machine)))
                .collect();
        }
        cx.notify();
    }

    /// Writes the server into the settings of `client`. Nothing while it does not run.
    pub fn install_client(&mut self, client: Client, cx: &mut Context<Self>) {
        let Some(agents) = &mut self.agents else {
            return;
        };
        let ServerStatus::Running(endpoint) = &agents.status else {
            return;
        };
        agents.problem = match client.install(endpoint, &agents.machine) {
            Ok(Installed::Written) => None,
            Ok(Installed::OpenUrl(url)) => {
                cx.open_url(&url);
                None
            }
            Err(error) => Some(error.to_string()),
        };
        self.look_at_clients(cx);
    }

    /// Takes the server out of the settings of `client`.
    pub fn remove_client(&mut self, client: Client, cx: &mut Context<Self>) {
        if let Some(agents) = &mut self.agents {
            let removed = client.remove(&agents.machine);
            agents.problem = removed.err().map(|error| error.to_string());
        }
        self.look_at_clients(cx);
    }

    // -----------------------------------------------------------------------------------
    // Replies written by an agent
    // -----------------------------------------------------------------------------------

    /// The agents of this computer that can write a reply.
    pub fn reply_writers(&self) -> Vec<Found> {
        self.agents
            .as_ref()
            .map(|agents| writer::find(&agents.machine))
            .unwrap_or_default()
    }

    /// The reply an agent writes, or has written.
    pub fn agent_reply(&self) -> Option<&AgentReply> {
        self.agents.as_ref()?.reply.as_ref()
    }

    /// Has an agent write a reply. Nothing while there is another one.
    pub fn ask_agent(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        let Some(agents) = self.agents.as_mut().filter(|it| it.reply.is_none()) else {
            return;
        };
        let Ask {
            found,
            message_id,
            all,
            wishes,
        } = ask;
        let agent = found.agent;
        let (stop, ended) = (Stop::new(), Stop::new());
        agents.reply = Some(AgentReply::Writing {
            agent,
            stop: stop.clone(),
            ended: ended.clone(),
        });
        let machine = agents.machine.clone();
        let workplace = agents.folder.join("workplace");
        let stopped = stop.clone();
        let work = runtime().spawn(async move {
            // Also when the work is dropped half way.
            let _ended = ended.drop_guard();
            let question = writer::question(&engine, message_id, &wishes)
                .await
                .map_err(|error| error.to_string())?;
            writer::write(&found, &machine, &workplace, question, stop)
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| {
                let Some(agents) = state.agents.as_mut().filter(|_| !stopped.is_cancelled()) else {
                    return;
                };
                agents.reply = None;
                let outcome = outcome.unwrap_or_else(|error| Err(error.to_string()));
                cx.emit(match outcome {
                    Ok(text) => {
                        agents.reply = Some(AgentReply::Written {
                            agent,
                            message_id,
                            all,
                            text,
                        });
                        StateEvent::AgentWrote(message_id)
                    }
                    Err(reason) => StateEvent::AgentFailed(reason),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Stops the agent that writes. A reply that is already written stays.
    pub fn stop_agent(&mut self, cx: &mut Context<Self>) {
        if let Some(agents) = &mut self.agents
            && let Some(AgentReply::Writing { stop, .. }) = &agents.reply
        {
            stop.cancel();
            agents.reply = None;
            cx.notify();
        }
    }

    /// The reply an agent has written, as a draft to go on with. It is handed out once.
    pub fn take_agent_reply(&mut self, cx: &mut Context<Self>) -> Option<Draft> {
        let agents = self.agents.as_mut()?;
        let (message_id, all, text) = match agents.reply.take()? {
            AgentReply::Written {
                message_id,
                all,
                text,
                ..
            } => (message_id, all, text),
            writing => {
                agents.reply = Some(writing);
                return None;
            }
        };
        cx.notify();
        let message = self.engine.store().message(message_id).ok().flatten();
        let reply = message.and_then(|message| {
            let quote = quote(&message);
            self.reply_to(message_id, all, &quote.labels, &quote.date)
        });
        Some(Draft {
            body: text,
            // The message is gone since: what was written is not lost for all that.
            ..reply.unwrap_or_default()
        })
    }
}

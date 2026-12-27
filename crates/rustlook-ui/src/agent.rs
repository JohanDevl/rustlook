//! What the window shows of AI agents: the question asked of one that writes a reply, and
//! the news of what others did through the server.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, WeakEntity, Window, div, px,
};
use rustlook_mcp::Event;
use rustlook_mcp::writer::Found;

use crate::i18n::{Pair, Text, t};
use crate::state::{AgentReply, AppState, Ask};
use crate::workspace::{Workspace, folder_name};

pub(crate) const WRITING: Pair = Pair("is writing a reply…", "écrit une réponse…");
pub(crate) const STOP: Pair = Pair("Stop", "Arrêter");
pub(crate) const OPEN_REPLY: Pair = Pair("Open the reply of", "Ouvrir la réponse de");
pub(crate) const FAILED: Pair = Pair(
    "The reply could not be written",
    "La réponse n'a pas pu être écrite",
);
const NONE_FOUND: Pair = Pair(
    "No agent that can write a reply was found: Claude Code or Codex has to be installed.",
    "Aucun agent capable d'écrire une réponse n'a été trouvé : il faut Claude Code ou Codex.",
);
const NOT_HERE: Pair = Pair(
    "The demo does not work with agents",
    "La démo ne travaille pas avec les agents",
);
const BUSY: Pair = Pair(
    "An agent is already writing a reply",
    "Un agent écrit déjà une réponse",
);
const WISHES: Pair = Pair(
    "What should it say? (optional)",
    "Que doit-elle dire ? (facultatif)",
);
const EVERYONE: Pair = Pair("Reply to everyone", "Répondre à tout le monde");
const WHERE_IT_GOES: Pair = Pair(
    "The agent gets the text of the conversation, which goes to its provider with your own account. You read the reply before anything is sent.",
    "L'agent reçoit le texte de la conversation, qui part chez son fournisseur avec votre propre compte. Vous relisez la réponse avant tout envoi.",
);
const WRITE_WITH: Pair = Pair("Write with", "Écrire avec");
const OPEN: Pair = Pair("Open", "Ouvrir");

/// The question to an agent, while it is being written.
struct Question {
    workspace: WeakEntity<Workspace>,
    message_id: i64,
    found: Vec<Found>,
    wishes: Entity<InputState>,
    everyone: bool,
    _subscription: Subscription,
}

/// Asks what the reply to the open message should say, and which agent writes it. When one is
/// already written, opens it instead.
pub(crate) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let state = workspace.state().read(cx);
    match state.agent_reply() {
        Some(AgentReply::Writing { .. }) => return window.push_notification(BUSY.t(), cx),
        Some(AgentReply::Written { .. }) => return workspace.open_agent_reply(window, cx),
        None => {}
    }
    if !state.has_agents() {
        return window.push_notification(NOT_HERE.t(), cx);
    }
    let Some(message_id) = state.opened.as_ref().map(|opened| opened.message.id) else {
        return window.push_notification(t(Text::OpenAMessageFirst), cx);
    };
    let found = state.reply_writers();
    if found.is_empty() {
        return window.push_notification(NONE_FOUND.t(), cx);
    }
    let owner = cx.entity().downgrade();
    let question = cx.new(|cx| {
        let wishes = cx.new(|cx| InputState::new(window, cx).placeholder(WISHES.t()));
        let subscription = cx.subscribe_in(
            &wishes,
            window,
            |this: &mut Question, _, event: &InputEvent, window, cx| {
                // Enter asks the first agent.
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(found) = this.found.first().cloned()
                {
                    this.ask(found, window, cx);
                }
            },
        );
        Question {
            workspace: owner,
            message_id,
            found,
            wishes,
            everyone: false,
            _subscription: subscription,
        }
    });
    let wishes = question.read(cx).wishes.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let question = question.clone();
        dialog
            .title(t(Text::ReplyWithAgent))
            .w(px(520.))
            .content(move |content, _, _| content.child(question.clone()))
    });
    window.defer(cx, move |window, cx| {
        wishes.update(cx, |wishes, cx| wishes.focus(window, cx));
    });
}

impl Question {
    fn ask(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let ask = Ask {
            found,
            message_id: self.message_id,
            all: self.everyone,
            wishes: self.wishes.read(cx).value().to_string(),
        };
        window.close_dialog(cx);
        _ = self.workspace.update(cx, |workspace, cx| {
            workspace
                .state()
                .clone()
                .update(cx, |state, cx| state.ask_agent(ask, cx));
        });
        // The user goes on reading meanwhile, once the dialog has let go of the keyboard.
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            _ = workspace.update(cx, |workspace, cx| workspace.focus_list(window, cx));
        });
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(Input::new(&self.wishes).aria_label(WISHES.t()))
            .child(
                Checkbox::new("agent-everyone")
                    .label(EVERYONE.t())
                    .checked(self.everyone)
                    .on_change(cx.listener(|this, everyone: &bool, _, cx| {
                        this.everyone = *everyone;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(WHERE_IT_GOES.t()),
            )
            .child(h_flex().gap_2().children(self.found.iter().enumerate().map(
                |(index, found)| {
                    let asked = found.clone();
                    Button::new(("agent-write", index))
                        .small()
                        .when(index == 0, |button| button.primary())
                        .label(format!("{} {}", WRITE_WITH.t(), found.agent.name()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask(asked.clone(), window, cx);
                        }))
                },
            )))
    }
}

/// Tells what agents did through the server in a mailbox, whichever one the window shows, and
/// while there was no window too.
pub(crate) fn tell(state: &Entity<AppState>, window: &mut Window, cx: &mut Context<Workspace>) {
    let news = state.update(cx, |state, _| state.take_agent_news());
    for event in &news {
        tell_one(state, event, window, cx);
    }
}

fn tell_one(
    state: &Entity<AppState>,
    event: &Event,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let titled = |subject: &str| match subject.trim() {
        "" => t(Text::NoSubject).to_owned(),
        subject => subject.to_owned(),
    };
    let text = match event {
        Event::DraftSaved { subject, .. } => format!(
            "{} {}",
            Pair(
                "An agent saved a draft:",
                "Un agent a enregistré un brouillon :"
            )
            .t(),
            titled(subject)
        ),
        Event::Sent { subject, to } => format!(
            "{} {to} : {}",
            Pair(
                "An agent sent a message to",
                "Un agent a envoyé un message à"
            )
            .t(),
            titled(subject)
        ),
        Event::Moved { count, folder_id } => {
            let folders = &state.read(cx).folders;
            let folder = folders.iter().find(|folder| folder.id == *folder_id);
            format!(
                "{} {} ({count})",
                Pair(
                    "An agent moved messages to",
                    "Un agent a déplacé des messages vers"
                )
                .t(),
                folder.map(folder_name).unwrap_or_default()
            )
        }
        Event::Deleted { count } => format!(
            "{} ({count})",
            Pair(
                "An agent deleted messages",
                "Un agent a supprimé des messages"
            )
            .t()
        ),
    };
    let text = match state.read(cx).sender_to_show() {
        Some(mailbox) => format!("{text} [{mailbox}]"),
        None => text,
    };
    // Over the folders: the web view of the reading pane would cover it on the right.
    let notice = Notification::info(text).placement(Anchor::BottomLeft);
    let notice = match event {
        Event::DraftSaved { message_id, .. } => {
            let (owner, id) = (cx.entity().downgrade(), *message_id);
            let state = state.clone();
            notice.action(move |_, _, cx| {
                let (owner, state) = (owner.clone(), state.clone());
                Button::new("agent-draft-open")
                    .primary()
                    .xsmall()
                    .label(OPEN.t())
                    .on_click(cx.listener(move |notice, _, window, cx| {
                        notice.dismiss(window, cx);
                        _ = owner.update(cx, |workspace, cx| {
                            if workspace.compose().is_some() {
                                window.push_notification(t(Text::UpdateCloseMessage), cx);
                            } else {
                                workspace.show_mailbox(&state, window, cx);
                                workspace.edit_draft(id, window, cx);
                            }
                        });
                    }))
            })
        }
        // Done without asking: it stays until the user has seen it.
        _ => notice.autohide(false),
    };
    window.push_notification(notice, cx);
}

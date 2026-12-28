//! The card of a meeting over an invitation, an answer or a cancellation: when and where it
//! takes place, and what can be done about it.
//!
//! An answer is prepared in the card itself, then confirmed there: its first button only
//! opens the form, and nothing leaves before the second one. The card stands above the text
//! of the message, where the web view that draws it never covers the form.

use gpui_kit::assets::IconName;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _, button::Button,
    button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, px,
};
use jiff::tz::TimeZone;
use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
use rustlook_core::owa_source;
use rustlook_core::source::WriteKind;
use rustlook_core::store::{Meeting, MessageKind, Standing};

use crate::dates;
use crate::i18n::{Pair, Text, language, t};
use crate::settings::fields::{moment, moment_text};
use crate::state::{AppState, MeetingDone, MeetingView, Opened, StateEvent};
use crate::workspace::Workspace;

const MEETING: Pair = Pair("Meeting", "Réunion");
const YOUR_ANSWER: Pair = Pair("Your answer", "Votre réponse");
const WHEN_UNKNOWN: Pair = Pair("No date", "Sans date");
pub(crate) const SERIES: Pair = Pair("Part of a series", "Fait partie d'une série");
pub(crate) const ORGANIZED_BY: Pair = Pair("Organized by", "Organisée par");
const CONFLICT: Pair = Pair("Conflicts with", "En conflit avec");
const CONFLICTS: Pair = Pair(
    "other meetings at that time",
    "autres réunions à cette heure",
);
const ONE_CONFLICT: Pair = Pair("another meeting", "une autre réunion");
const NO_CONFLICT: Pair = Pair("No conflicts", "Aucun conflit");
const OUT_OF_DATE: Pair = Pair(
    "This invitation is out of date: the meeting has changed since.",
    "Cette invitation n'est plus à jour : la réunion a changé depuis.",
);
pub(crate) const YOURS: Pair = Pair(
    "You organize this meeting.",
    "Vous organisez cette réunion.",
);
pub(crate) const CANCELLED: Pair = Pair(
    "This meeting was cancelled.",
    "Cette réunion a été annulée.",
);
const UNAVAILABLE: Pair = Pair(
    "The details of the meeting could not be read",
    "Les détails de la réunion n'ont pas pu être lus",
);
pub(crate) const YOU_ACCEPTED: Pair = Pair("You accepted.", "Vous avez accepté.");
pub(crate) const YOU_TENTATIVE: Pair = Pair(
    "You answered: tentative.",
    "Vous avez répondu : provisoire.",
);
pub(crate) const YOU_FOLLOW: Pair = Pair("You follow this meeting.", "Vous suivez cette réunion.");
pub(crate) const YOU_DECLINED: Pair = Pair("You declined.", "Vous avez refusé.");
const THEY_ACCEPTED: Pair = Pair("accepted", "a accepté");
const THEY_TENTATIVE: Pair = Pair("answered: tentative", "a répondu : provisoire");
const THEY_DECLINED: Pair = Pair("declined", "a refusé");
const THEY_ANSWERED: Pair = Pair("answered", "a répondu");
const THEY_PROPOSE: Pair = Pair("Proposes another time:", "Propose une autre heure :");
const COMMENT: Pair = Pair(
    "Add a message (optional)",
    "Ajouter un message (facultatif)",
);
const NOTIFY: Pair = Pair("Email the organizer", "Envoyer un e-mail à l'organisateur");
const PROPOSE: Pair = Pair("Propose another time", "Proposer une autre heure");
const FROM: Pair = Pair("From", "De");
const UNTIL: Pair = Pair("To", "À");
const WRONG_TIME: Pair = Pair(
    "Give another time as 2027-01-15 14:30, ending after it starts.",
    "Donnez une autre heure, comme 2027-01-15 14:30, avec une fin après le début.",
);
const SEND_ANSWER: Pair = Pair("Send the answer", "Envoyer la réponse");
const SAVE_ANSWER: Pair = Pair("Answer without an email", "Répondre sans e-mail");
const ANSWERED: Pair = Pair("Your answer was sent.", "Votre réponse a été envoyée.");
const SAVED: Pair = Pair(
    "Your calendar was updated. The organizer was not told.",
    "Votre calendrier est à jour. L'organisateur n'a pas été prévenu.",
);
const REMOVED: Pair = Pair(
    "The meeting was removed from your calendar.",
    "La réunion a été retirée de votre calendrier.",
);
/// The server may have done it all the same: a lost connection does not say.
const FAILED: Pair = Pair(
    "The server did not confirm. Look at your calendar before trying again",
    "Le serveur n'a pas confirmé. Regardez votre calendrier avant de réessayer",
);
const NOTHING_TO_ANSWER: Pair = Pair(
    "Open an invitation that can be answered first.",
    "Ouvrez d'abord une invitation à laquelle répondre.",
);
const NO_NEW_TIME: Pair = Pair(
    "No other time can be proposed for this meeting.",
    "Aucune autre heure ne peut être proposée pour cette réunion.",
);
const NOT_FOLLOWED: Pair = Pair(
    "This meeting cannot be followed: accept or decline it.",
    "Cette réunion ne peut pas être suivie : acceptez-la ou refusez-la.",
);
const NOTHING_TO_REMOVE: Pair = Pair(
    "This message does not cancel a meeting of your calendar.",
    "Ce message n'annule aucune réunion de votre calendrier.",
);
pub(crate) const NOTHING_TO_JOIN: Pair = Pair(
    "This meeting has no online link.",
    "Cette réunion n'a pas de lien en ligne.",
);

/// The answers, in the order of Outlook.
const ANSWERS: [(MeetingAnswer, &str, &str, Pair, IconName); 4] = [
    (
        MeetingAnswer::Accept,
        "meeting-accept",
        "accept_meeting",
        Pair("Accept", "Accepter"),
        IconName::Check,
    ),
    (
        MeetingAnswer::Tentative,
        "meeting-tentative",
        "tentative_meeting",
        Pair("Tentative", "Provisoire"),
        IconName::CircleQuestionMark,
    ),
    (
        MeetingAnswer::Decline,
        "meeting-decline",
        "decline_meeting",
        Pair("Decline", "Refuser"),
        IconName::X,
    ),
    (
        MeetingAnswer::Follow,
        "meeting-follow",
        "follow_meeting",
        Pair("Follow", "Suivre"),
        IconName::Eye,
    ),
];

/// The answer being prepared.
pub(crate) struct AnswerForm {
    /// The invitation it answers.
    message_id: i64,
    answer: MeetingAnswer,
    comment: Entity<TextareaState>,
    notify: bool,
    propose: bool,
    start: Entity<InputState>,
    end: Entity<InputState>,
    /// Why it did not go out.
    problem: Option<SharedString>,
}

impl AnswerForm {
    /// The answer as it stands. `None` when the time proposed is not one.
    fn reply(&self, meeting: &Meeting, cx: &gpui_kit::App) -> Option<MeetingReply> {
        let proposed = if self.propose {
            let start = moment(&self.start.read(cx).value())?;
            let end = moment(&self.end.read(cx).value())?;
            // The time it has already is not another one.
            if meeting.start == Some(start) && meeting.end == Some(end) {
                return None;
            }
            Some((start, end))
        } else {
            None
        };
        let reply = MeetingReply {
            answer: self.answer,
            // Nobody reads what is written to an organizer who is not told.
            comment: if self.notify {
                self.comment.read(cx).value().trim().to_owned()
            } else {
                String::new()
            },
            notify: self.notify,
            proposed,
        };
        reply.is_valid().then_some(reply)
    }
}

/// The meeting of the open message, once it is known.
fn ready(state: &AppState) -> Option<(&Opened, &Meeting)> {
    let opened = state.opened.as_ref()?;
    match &opened.meeting {
        Some(MeetingView::Ready(meeting)) => Some((opened, meeting)),
        _ => None,
    }
}

/// The open invitation, when the server says it can be answered.
fn answerable(state: &AppState) -> Option<(i64, &Meeting)> {
    let (opened, meeting) = ready(state)?;
    let invitation = opened.message.kind == Some(MessageKind::Invitation);
    (invitation && meeting.can_answer).then_some((opened.message.id, meeting))
}

impl Workspace {
    /// Whether an answer is being prepared.
    pub fn is_answering(&self) -> bool {
        self.answer.is_some()
    }

    /// Runs one of the commands about meetings.
    pub(crate) fn meeting_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state().read(cx);
        if command == "join_meeting" {
            let url = ready(state).and_then(|(_, meeting)| meeting.join_url.clone());
            match url {
                Some(url) => cx.open_url(&url),
                None => window.push_notification(NOTHING_TO_JOIN.t(), cx),
            }
            return;
        }
        if !state.may(WriteKind::Meetings) {
            window.push_notification(not_allowed(state), cx);
            return;
        }
        if command == "remove_meeting" {
            if ready(state).is_some_and(|(_, meeting)| meeting.can_remove) {
                self.state()
                    .clone()
                    .update(cx, |state, cx| state.remove_meeting(cx));
            } else {
                window.push_notification(NOTHING_TO_REMOVE.t(), cx);
            }
            return;
        }
        let (answer, propose) = match command {
            "accept_meeting" => (MeetingAnswer::Accept, false),
            "tentative_meeting" => (MeetingAnswer::Tentative, false),
            "decline_meeting" => (MeetingAnswer::Decline, false),
            "follow_meeting" => (MeetingAnswer::Follow, false),
            _ => (MeetingAnswer::Tentative, true),
        };
        self.prepare_answer(answer, propose, window, cx);
    }

    /// Opens the form of an answer, or changes the answer of the one that is open.
    fn prepare_answer(
        &mut self,
        answer: MeetingAnswer,
        propose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state().read(cx);
        let Some((message_id, meeting)) = answerable(state) else {
            window.push_notification(NOTHING_TO_ANSWER.t(), cx);
            return;
        };
        if state.meeting_busy() {
            return;
        }
        if propose && !meeting.can_propose {
            window.push_notification(NO_NEW_TIME.t(), cx);
            return;
        }
        if answer == MeetingAnswer::Follow && !meeting.can_follow {
            window.push_notification(NOT_FOLLOWED.t(), cx);
            return;
        }
        if let Some(form) = self
            .answer
            .as_mut()
            .filter(|form| form.message_id == message_id)
        {
            form.problem = None;
            if propose {
                // Declining and proposing another time go together too.
                if !form.answer.may_propose() {
                    form.answer = answer;
                }
                form.propose = true;
                form.notify = true;
            } else {
                form.answer = answer;
                form.propose &= answer.may_propose();
            }
            cx.notify();
            return;
        }
        let (start, end) = (
            meeting.start.map(moment_text).unwrap_or_default(),
            meeting.end.map(moment_text).unwrap_or_default(),
        );
        let comment = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder(COMMENT.t())
        });
        let line = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let start = line(start, window, cx);
        let end = line(end, window, cx);
        if propose {
            start.update(cx, |input, cx| input.focus(window, cx));
        } else {
            comment.update(cx, |input, cx| input.focus(window, cx));
        }
        self.answer = Some(AnswerForm {
            message_id,
            answer,
            comment,
            notify: true,
            propose,
            start,
            end,
            problem: None,
        });
        cx.notify();
    }

    /// The confirmation: sends the answer that was prepared.
    pub(crate) fn send_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state().clone();
        let Some(form) = &mut self.answer else {
            return;
        };
        let reply = {
            let state = state.read(cx);
            let Some((_, meeting)) = answerable(state)
                .filter(|(message_id, _)| *message_id == form.message_id)
                .filter(|_| !state.meeting_busy())
            else {
                return;
            };
            form.reply(meeting, cx)
        };
        match reply {
            Some(reply) => {
                form.problem = None;
                state.update(cx, |state, cx| state.answer_meeting(reply, cx));
                // The keys go back to the messages: the form only waits for the server.
                self.focus_list(window, cx);
            }
            None => form.problem = Some(WRONG_TIME.t().into()),
        }
        cx.notify();
    }

    /// Drops the answer being prepared.
    pub(crate) fn close_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.answer.take().is_some() {
            self.focus_list(window, cx);
            cx.notify();
        }
    }

    /// Another message is open: the answer prepared for the one before goes with it.
    pub(crate) fn drop_stale_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self
            .state()
            .read(cx)
            .opened
            .as_ref()
            .map(|opened| opened.message.id);
        if self
            .answer
            .as_ref()
            .is_some_and(|form| Some(form.message_id) != open)
        {
            self.close_answer(window, cx);
        }
    }

    /// How it went, in the mailbox that is shown: the form closes, or says why it did not.
    pub(crate) fn on_meeting_event(
        &mut self,
        event: &StateEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (StateEvent::MeetingDone(message_id, _) | StateEvent::MeetingFailed(message_id, _)) =
            event
        else {
            return;
        };
        let form = self
            .answer
            .as_mut()
            .filter(|form| form.message_id == *message_id);
        match (event, form) {
            (StateEvent::MeetingFailed(_, reason), Some(form)) => {
                form.problem = Some(failure(reason).into());
                cx.notify();
                return;
            }
            (StateEvent::MeetingDone(..), Some(_)) => self.answer = None,
            _ => {}
        }
        Self::tell_meeting(event, window, cx);
        cx.notify();
    }

    /// Tells how it went, for whichever mailbox. Leaves the form alone: message ids are only
    /// those of one mailbox.
    pub(crate) fn tell_meeting(event: &StateEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StateEvent::MeetingDone(_, done) => {
                let text = match done {
                    MeetingDone::Answered(_, true) => ANSWERED,
                    MeetingDone::Answered(_, false) => SAVED,
                    MeetingDone::Removed => REMOVED,
                };
                window.push_notification(text.t(), cx);
            }
            StateEvent::MeetingFailed(_, reason) => {
                let notice = Notification::error(failure(reason)).placement(Anchor::BottomLeft);
                window.push_notification(notice, cx);
            }
            _ => {}
        }
    }

    /// The card of the meeting. `None` for a message that is not about one.
    pub(crate) fn render_meeting(
        &self,
        opened: &Opened,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let content = match opened.meeting.as_ref()? {
            MeetingView::Loading => div()
                .text_sm()
                .text_color(muted)
                .child(t(Text::Loading))
                .into_any_element(),
            MeetingView::Failed(reason) => v_flex()
                .gap_1()
                .child(div().text_sm().child(UNAVAILABLE.t()))
                .child(div().text_xs().text_color(muted).child(reason.clone()))
                .into_any_element(),
            MeetingView::Ready(meeting) => {
                self.render_known(opened, meeting, cx).into_any_element()
            }
        };
        Some(
            v_flex()
                .id("meeting")
                .role(Role::Group)
                .aria_label(MEETING.t())
                .test_support()
                .flex_none()
                .mx_4()
                .mb_3()
                .p_3()
                .gap_2()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted)
                .child(content)
                .into_any_element(),
        )
    }

    fn render_known(
        &self,
        opened: &Opened,
        meeting: &Meeting,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let zone = TimeZone::system();
        let kind = opened.message.kind.unwrap_or_default();
        let when = match (meeting.start, meeting.end) {
            (Some(start), Some(end)) => dates::span(start, end, meeting.all_day, &zone, language()),
            _ => WHEN_UNKNOWN.t().to_owned(),
        };
        let line = |icon: IconName, text: String| {
            h_flex()
                .gap_2()
                .items_start()
                .text_sm()
                .child(Icon::new(icon).small().text_color(muted))
                .child(div().flex_1().min_w_0().child(text))
        };
        let sender = &opened.message.sender;
        let elsewhere = !meeting.organizer.address.is_empty()
            && kind != MessageKind::Answer
            && !meeting
                .organizer
                .address
                .eq_ignore_ascii_case(&sender.address);
        let host = meeting.join_url.as_deref().map(host_of);
        let notice = standing_text(kind, meeting, sender.label());
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(line(IconName::Calendar, when).font_weight(FontWeight::SEMIBOLD))
                            .when(meeting.recurring, |lines| {
                                lines.child(line(IconName::Repeat, SERIES.t().into()))
                            })
                            .when(!meeting.location.is_empty(), |lines| {
                                lines.child(line(IconName::MapPin, meeting.location.clone()))
                            })
                            .when(elsewhere, |lines| {
                                lines.child(line(
                                    IconName::User,
                                    format!("{} {}", ORGANIZED_BY.t(), meeting.organizer.label()),
                                ))
                            })
                            .when(kind == MessageKind::Invitation, |lines| {
                                let clash = meeting.conflict_count > 0;
                                let icon = if clash {
                                    IconName::TriangleAlert
                                } else {
                                    IconName::Check
                                };
                                lines.child(
                                    line(icon, conflict_text(meeting))
                                        .when(clash, |line| line.text_color(cx.theme().warning)),
                                )
                            }),
                    )
                    .when_some(
                        host.filter(|_| kind == MessageKind::Invitation),
                        |row, host| {
                            row.child(
                                Button::new("join-meeting")
                                    .small()
                                    .primary()
                                    .icon(Icon::new(IconName::Video))
                                    .label(t(Text::JoinMeeting))
                                    // Where it leads, before it is followed.
                                    .tooltip(host)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.perform("join_meeting", window, cx);
                                    })),
                            )
                        },
                    ),
            )
            .when_some(notice, |card, notice| {
                card.child(div().text_sm().child(notice))
            })
            .when_some(meeting.proposed, |card, (start, end)| {
                card.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!(
                            "{} {}",
                            THEY_PROPOSE.t(),
                            dates::span(start, end, false, &zone, language())
                        )),
                )
            })
            .children(self.render_choices(opened, meeting, cx))
    }

    /// What can be done about the meeting, with the form of the answer when it is open.
    fn render_choices(
        &self,
        opened: &Opened,
        meeting: &Meeting,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let kind = opened.message.kind.unwrap_or_default();
        let answer = kind == MessageKind::Invitation && meeting.can_answer;
        let remove = kind == MessageKind::Cancellation && meeting.can_remove;
        if !answer && !remove {
            return None;
        }
        let state = self.state().read(cx);
        if !state.may(WriteKind::Meetings) {
            return Some(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().min_w_0().child(not_allowed(state)))
                    .child(
                        Button::new("meeting-in-outlook")
                            .small()
                            .icon(Icon::new(IconName::ExternalLink))
                            .label(t(Text::OpenInOutlook))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.perform("open_in_outlook", window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        let busy = state.meeting_busy();
        let button = |id: &'static str,
                      icon: IconName,
                      label: &'static str,
                      command: &'static str,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .icon(Icon::new(icon))
                .label(label)
                .loading(busy && remove)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.perform(command, window, cx);
                }))
        };
        if remove {
            return Some(
                h_flex()
                    .child(button(
                        "meeting-remove",
                        IconName::CalendarX,
                        t(Text::RemoveMeeting),
                        "remove_meeting",
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        let form = self
            .answer
            .as_ref()
            .filter(|form| form.message_id == opened.message.id);
        // The answer being prepared, or the one that was given.
        let chosen = match form {
            Some(form) => form.answer.standing(),
            None => meeting.standing,
        };
        let buttons = h_flex()
            .gap_2()
            .flex_wrap()
            .children(
                ANSWERS
                    .into_iter()
                    .filter(|(answer, ..)| *answer != MeetingAnswer::Follow || meeting.can_follow)
                    .map(|(answer, id, command, label, icon)| {
                        button(id, icon, label.t(), command, cx)
                            .selected(chosen == answer.standing())
                    }),
            )
            .when(meeting.can_propose, |row| {
                row.child(
                    button(
                        "meeting-propose",
                        IconName::Clock,
                        t(Text::ProposeTime),
                        "propose_time",
                        cx,
                    )
                    .selected(form.is_some_and(|form| form.propose)),
                )
            });
        Some(
            v_flex()
                .gap_2()
                .child(buttons)
                .when_some(form, |choices, form| {
                    choices.child(Self::render_form(form, meeting, busy, cx))
                })
                .into_any_element(),
        )
    }

    fn render_form(
        form: &AnswerForm,
        meeting: &Meeting,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let time = |label: Pair, input: &Entity<InputState>| {
            h_flex().gap_1().text_sm().child(label.t()).child(
                div().w(px(160.)).child(
                    Input::new(input)
                        .aria_label(label.t())
                        .small()
                        .disabled(busy),
                ),
            )
        };
        let proposes = meeting.can_propose && form.answer.may_propose();
        v_flex()
            .id("meeting-answer")
            .role(Role::Form)
            .aria_label(YOUR_ANSWER.t())
            .test_support()
            .gap_2()
            .when(form.notify, |column| {
                column.child(
                    Textarea::new(&form.comment)
                        .aria_label(COMMENT.t())
                        .small()
                        .disabled(busy),
                )
            })
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        Checkbox::new("meeting-notify")
                            .label(NOTIFY.t())
                            .checked(form.notify)
                            .disabled(busy)
                            .on_change(cx.listener(|this, notify: &bool, _, cx| {
                                if let Some(form) = &mut this.answer {
                                    form.notify = *notify;
                                    // A time is proposed to somebody.
                                    form.propose &= *notify;
                                    form.problem = None;
                                }
                                cx.notify();
                            })),
                    )
                    .when(proposes, |row| {
                        row.child(
                            Checkbox::new("meeting-other-time")
                                .label(PROPOSE.t())
                                .checked(form.propose)
                                .disabled(busy)
                                .on_change(cx.listener(|this, propose: &bool, _, cx| {
                                    if let Some(form) = &mut this.answer {
                                        form.propose = *propose;
                                        form.notify |= *propose;
                                        form.problem = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(form.propose, |row| {
                        row.child(time(FROM, &form.start))
                            .child(time(UNTIL, &form.end))
                    }),
            )
            .when_some(form.problem.clone(), |column, problem| {
                column.child(div().text_xs().text_color(cx.theme().danger).child(problem))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("meeting-send")
                            .small()
                            .primary()
                            .loading(busy)
                            .label(
                                if form.notify {
                                    SEND_ANSWER
                                } else {
                                    SAVE_ANSWER
                                }
                                .t(),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_answer(window, cx);
                            })),
                    )
                    .child(
                        Button::new("meeting-cancel")
                            .small()
                            .ghost()
                            .label(t(Text::Cancel))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_answer(window, cx);
                            })),
                    ),
            )
    }
}

fn failure(reason: &str) -> String {
    format!("{}: {reason}", FAILED.t())
}

/// Why meetings cannot be answered from here.
fn not_allowed(state: &AppState) -> &'static str {
    let wanted = state
        .config()
        .mailbox
        .allows(rustlook_core::config::Write::Meetings);
    if wanted && !owa_source::PROVEN.allows(WriteKind::Meetings) {
        t(Text::WritesUntried)
    } else {
        t(Text::ReadOnlyNotice)
    }
}

/// Where the message and the meeting stand, in a sentence.
fn standing_text(kind: MessageKind, meeting: &Meeting, sender: &str) -> Option<String> {
    let text = match kind {
        MessageKind::Message => return None,
        MessageKind::Cancellation => CANCELLED.t().to_owned(),
        MessageKind::Answer => {
            let did = match meeting.standing {
                Standing::Accepted => THEY_ACCEPTED,
                Standing::Tentative | Standing::Followed => THEY_TENTATIVE,
                Standing::Declined => THEY_DECLINED,
                Standing::Unanswered | Standing::Organizer => THEY_ANSWERED,
            };
            format!("{sender} {}.", did.t())
        }
        MessageKind::Invitation if meeting.out_of_date => OUT_OF_DATE.t().to_owned(),
        MessageKind::Invitation => match meeting.standing {
            Standing::Unanswered => return None,
            Standing::Organizer => YOURS,
            Standing::Accepted => YOU_ACCEPTED,
            Standing::Tentative => YOU_TENTATIVE,
            Standing::Followed => YOU_FOLLOW,
            Standing::Declined => YOU_DECLINED,
        }
        .t()
        .to_owned(),
    };
    Some(text)
}

fn conflict_text(meeting: &Meeting) -> String {
    match (meeting.conflict_count, &meeting.conflicts[..]) {
        (0, _) => NO_CONFLICT.t().to_owned(),
        (1, []) => format!("{} {}", CONFLICT.t(), ONE_CONFLICT.t()),
        (count, []) => format!("{} {count} {}", CONFLICT.t(), CONFLICTS.t()),
        (count, names) => {
            let more = count.saturating_sub(names.len());
            let names = names.join(", ");
            if more > 0 {
                format!("{} {names} (+{more})", CONFLICT.t())
            } else {
                format!("{} {names}", CONFLICT.t())
            }
        }
    }
}

/// The site a link leads to.
pub(crate) fn host_of(url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

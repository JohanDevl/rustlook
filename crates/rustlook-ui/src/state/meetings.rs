//! The meeting of the open message: what it is about, and the answer to an invitation.

use std::future::Future;

use gpui_kit::Context;
use rustlook_core::engine::EngineResult;
use rustlook_core::meetings::{MeetingAnswer, MeetingReply};
use rustlook_core::store::{Meeting, Message, MessageKind};

use super::{AppState, StateEvent};

/// The meeting the open message is about, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingView {
    Loading,
    Ready(Meeting),
    Failed(String),
}

/// What was done about a meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingDone {
    /// Answered, and whether the organizer was told.
    Answered(MeetingAnswer, bool),
    /// Taken out of the calendar.
    Removed,
}

/// The meetings of a mailbox, as the window works with them.
#[derive(Default)]
pub(super) struct Meetings {
    /// The message whose answer is on its way. One at a time.
    pub(super) busy: Option<i64>,
    /// The message that was just dealt with, and its line in the list: the server may file
    /// it away, and the next line then takes its place.
    pub(super) dealt_with: Option<(i64, usize)>,
}

fn is_meeting(message: &Message) -> bool {
    message.kind.is_some_and(MessageKind::is_meeting)
}

impl AppState {
    /// What the cache knows of the meeting of a message, while the server is asked.
    pub(super) fn meeting_view(&self, message: &Message) -> Option<MeetingView> {
        is_meeting(message).then(|| match self.engine.cached_meeting(message.id) {
            Ok(Some(meeting)) => MeetingView::Ready(meeting),
            _ => MeetingView::Loading,
        })
    }

    /// Asks the server for the meeting of the open message, when it is about one. Its body
    /// came first: that is where the way into the meeting is found.
    pub(super) fn load_meeting(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.opened.as_ref().map(|opened| opened.message.clone()) else {
            return;
        };
        let view = self.meeting_view(&message);
        if let Some(opened) = &mut self.opened {
            opened.meeting = view;
        }
        if !is_meeting(&message) {
            return;
        }
        cx.notify();
        let engine = self.engine.clone();
        let id = message.id;
        let work = self.engine_task(cx, async move { engine.meeting(id).await });
        self.meeting_task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| {
                // An answer on its way knows better than what was asked before it.
                if state.meetings.busy != Some(id) {
                    state.show_meeting(id, outcome, cx);
                }
            });
        }));
    }

    fn show_meeting(
        &mut self,
        id: i64,
        outcome: Option<EngineResult<Option<Meeting>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(opened) = self
            .opened
            .as_mut()
            .filter(|opened| opened.message.id == id)
        else {
            return;
        };
        opened.meeting = match outcome {
            Some(Ok(meeting)) => meeting.map(MeetingView::Ready),
            Some(Err(error)) => Some(MeetingView::Failed(error.to_string())),
            None => Some(MeetingView::Failed("the work stopped unexpectedly".into())),
        };
        cx.notify();
    }

    /// Whether an answer about the open message is on its way.
    pub fn meeting_busy(&self) -> bool {
        self.meetings.busy.is_some()
            && self.meetings.busy == self.opened.as_ref().map(|opened| opened.message.id)
    }

    /// Answers the invitation that is open. Only ever called after the user confirmed.
    pub fn answer_meeting(&mut self, reply: MeetingReply, cx: &mut Context<Self>) {
        let done = MeetingDone::Answered(reply.answer, reply.notify);
        self.change_meeting(
            done,
            async move |engine, id| engine.answer_meeting(id, &reply).await,
            cx,
        );
    }

    /// Takes the meeting that the open message calls off out of the calendar.
    pub fn remove_meeting(&mut self, cx: &mut Context<Self>) {
        self.change_meeting(
            MeetingDone::Removed,
            async move |engine, id| engine.remove_meeting(id).await,
            cx,
        );
    }

    fn change_meeting<F>(
        &mut self,
        done: MeetingDone,
        work: impl FnOnce(rustlook_core::engine::MailEngine, i64) -> F + Send + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = EngineResult<()>> + Send,
    {
        let Some(id) = self.opened.as_ref().map(|opened| opened.message.id) else {
            return;
        };
        if self.meetings.busy.is_some() {
            return;
        }
        self.meetings.busy = Some(id);
        self.meeting_task = None;
        cx.notify();
        let work = self.draft_task(cx, async move |engine, _| work(engine, id).await);
        // Not tied to the open message: it goes on when the user reads something else.
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            _ = this.update(cx, |state, cx| state.meeting_changed(id, done, outcome, cx));
        })
        .detach();
    }

    fn meeting_changed(
        &mut self,
        id: i64,
        done: MeetingDone,
        outcome: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.meetings.busy = None;
        if let Err(reason) = outcome {
            tracing::warn!(%reason, "the meeting could not be changed");
            cx.emit(StateEvent::MeetingFailed(id, reason));
            cx.notify();
            return;
        }
        let open = self.opened.as_ref().map(|opened| opened.message.id) == Some(id);
        if open {
            let cached = self.engine.cached_meeting(id);
            self.show_meeting(id, Some(cached), cx);
            if self.selected == Some(id) {
                self.meetings.dealt_with = self.position(id).map(|position| (id, position));
            }
        }
        cx.emit(StateEvent::MeetingDone(id, done));
        cx.notify();
        // The answer in the sent items, the invitation where the server put it, and the
        // calendar as the answer left it.
        self.outdate_calendar();
        self.sync(cx);
    }

    /// Opens the next message once the one that was dealt with has left the list.
    pub(super) fn follow_meeting(&mut self, cx: &mut Context<Self>) {
        if let Some((id, position)) = self.meetings.dealt_with
            && self.position(id).is_none()
        {
            self.meetings.dealt_with = None;
            self.select_place(position, cx);
        }
    }
}

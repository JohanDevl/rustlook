//! The compose pane: recipients, subject, text and files of the message being written.
//!
//! It takes the place of the reading pane. The text is typed in Markdown (see
//! `rustlook_core::compose`). The draft saves itself on the server a moment after the last
//! keystroke, and nothing is ever sent without the user confirming in a dialog.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::base::Disableable as _;
use gpui_kit::component::input::{
    IndentInline, Input, InputEvent, InputState, OutdentInline, Textarea, TextareaState,
};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _, button::Button,
    button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, px,
};
use rustlook_core::compose::{
    ATTACHMENTS_LIMIT, ComposeKind, Draft, DraftAttachment, Problem, format_recipient,
    format_recipients, format_size, parse_recipients,
};
use rustlook_core::engine::EngineError;
use rustlook_core::source::WriteKind;
use rustlook_core::store::Recipient;

use crate::i18n::{Text, t};
use crate::keymap;
use crate::state::AppState;

/// How long after the last keystroke the draft is saved.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);

/// What the pane tells the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeEvent {
    /// The pane is done: closed with its draft kept, discarded, or sent.
    Closed,
    Sent,
    /// The pane stays although it was to close: the server did not take the draft.
    Kept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    To,
    Cc,
    Bcc,
    Subject,
    Body,
}

/// Where the draft stands with the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing typed since it was opened or saved.
    Clean,
    Edited,
    Saving,
    Saved,
    NotSaved(String),
    Sending,
}

/// What waits for the call in flight to end. Calls go one at a time, so that a draft is
/// never created twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Save,
    Send,
    Close,
    Discard,
}

pub struct ComposeView {
    state: Entity<AppState>,
    /// The parts of the draft that are not in a field: its kind, its ids, its quote, its
    /// files. The fields are read into it by `read_fields`.
    draft: Draft,
    to: Entity<InputState>,
    cc: Entity<InputState>,
    bcc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    show_bcc: bool,
    /// People offered for the recipient being typed, and the field they are offered for.
    suggestions: Vec<Recipient>,
    suggesting: Option<Field>,
    suggestion_task: Option<Task<()>>,
    status: Status,
    /// What keeps the message from being sent, said under the fields.
    notice: Option<String>,
    busy: bool,
    next: Option<Next>,
    /// Closing was held back because the draft could not be saved, and nothing was typed
    /// since: closing again gives the changes up.
    close_held: bool,
    autosave: Option<Task<()>>,
    work: Option<Task<()>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposeEvent> for ComposeView {}

impl Focusable for ComposeView {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The entry being typed in a recipient field: what follows the last separator.
fn typed_entry(field: &str) -> &str {
    let start = field
        .rfind([',', ';'])
        .map(|separator| separator + 1)
        .unwrap_or(0);
    field[start..].trim()
}

/// `field` with the entry being typed replaced by `person`, ready for the next one.
fn with_person(field: &str, person: &Recipient) -> String {
    let kept = field
        .rfind([',', ';'])
        .map(|separator| field[..=separator].trim_end())
        .unwrap_or("");
    let separator = if kept.is_empty() { "" } else { " " };
    format!("{kept}{separator}{}, ", format_recipient(person))
}

fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::NoRecipient => t(Text::NoRecipient).to_owned(),
        Problem::InvalidAddress(entry) => format!("« {entry} » {}", t(Text::InvalidAddress)),
        Problem::AttachmentsTooLarge { total, limit } => format!(
            "{} : {} ({} {})",
            t(Text::AttachmentsTooLarge),
            format_size(*total),
            t(Text::Limit),
            format_size(*limit)
        ),
        Problem::MissingAttachment(name) => format!("{} : {name}", t(Text::AttachmentMissing)),
        Problem::EmptySubject => t(Text::EmptySubjectWarning).to_owned(),
        Problem::EmptyBody => t(Text::EmptyBodyWarning).to_owned(),
    }
}

impl ComposeView {
    pub fn new(
        state: Entity<AppState>,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let line = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let to = line(format_recipients(&draft.to), window, cx);
        let cc = line(format_recipients(&draft.cc), window, cx);
        let bcc = line(format_recipients(&draft.bcc), window, cx);
        let subject = line(draft.subject.clone(), window, cx);
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(12)
                .placeholder(t(Text::WriteHere))
                .default_value(draft.body.clone())
        });
        let subscriptions = vec![
            cx.subscribe_in(&to, window, |this, _, event, window, cx| {
                this.on_field_event(Field::To, event, window, cx)
            }),
            cx.subscribe_in(&cc, window, |this, _, event, window, cx| {
                this.on_field_event(Field::Cc, event, window, cx)
            }),
            cx.subscribe_in(&bcc, window, |this, _, event, window, cx| {
                this.on_field_event(Field::Bcc, event, window, cx)
            }),
            cx.subscribe_in(&subject, window, |this, _, event, window, cx| {
                this.on_field_event(Field::Subject, event, window, cx)
            }),
            cx.subscribe_in(&body, window, |this, _, event, window, cx| {
                this.on_field_event(Field::Body, event, window, cx)
            }),
        ];
        // An agent wrote this text and the server does not have it yet.
        let unsaved = draft.remote_id.is_none() && !draft.body.trim().is_empty();
        let mut view = ComposeView {
            show_bcc: !draft.bcc.is_empty() || state.read(cx).always_show_bcc(),
            state,
            draft,
            to,
            cc,
            bcc,
            subject,
            body,
            suggestions: Vec::new(),
            suggesting: None,
            suggestion_task: None,
            status: if unsaved {
                Status::Edited
            } else {
                Status::Clean
            },
            notice: None,
            busy: false,
            next: None,
            close_held: false,
            autosave: None,
            work: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        // A reply already knows whom it goes to: the cursor starts in the text. A message to
        // someone picked in the window, with nothing written yet, starts with its subject.
        let first = if view.draft.recipient_count() == 0 {
            Field::To
        } else if view.draft.kind == ComposeKind::New
            && view.draft.subject.is_empty()
            && view.draft.body.is_empty()
        {
            Field::Subject
        } else {
            Field::Body
        };
        view.focus_field(first, window, cx);
        if unsaved {
            view.schedule_autosave(cx);
        }
        view
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// What keeps the message from being sent, when the user tried.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The people offered for the recipient being typed.
    pub fn suggestions(&self) -> &[Recipient] {
        &self.suggestions
    }

    /// The draft as the fields have it now.
    pub fn draft(&mut self, cx: &mut Context<Self>) -> &Draft {
        self.read_fields(cx);
        &self.draft
    }

    fn input(&self, field: Field) -> Option<&Entity<InputState>> {
        match field {
            Field::To => Some(&self.to),
            Field::Cc => Some(&self.cc),
            Field::Bcc => Some(&self.bcc),
            Field::Subject => Some(&self.subject),
            Field::Body => None,
        }
    }

    fn focus_field(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        match self.input(field) {
            Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            None => self.body.update(cx, |body, cx| body.focus(window, cx)),
        }
    }

    /// The fields in the order Tab walks them.
    fn order(&self) -> Vec<Field> {
        let mut order = vec![Field::To, Field::Cc];
        if self.show_bcc {
            order.push(Field::Bcc);
        }
        order.extend([Field::Subject, Field::Body]);
        order
    }

    fn focused_field(&self, window: &Window, cx: &gpui_kit::App) -> Option<Field> {
        self.order()
            .into_iter()
            .find(|field| match self.input(*field) {
                Some(input) => input.focus_handle(cx).is_focused(window),
                None => self.body.focus_handle(cx).is_focused(window),
            })
    }

    fn step_field(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.order();
        let current = self
            .focused_field(window, cx)
            .and_then(|field| order.iter().position(|other| *other == field))
            .unwrap_or(0) as isize;
        let target = (current + step).clamp(0, order.len() as isize - 1) as usize;
        self.clear_suggestions();
        self.focus_field(order[target], window, cx);
        cx.notify();
    }

    fn clear_suggestions(&mut self) {
        self.suggestions.clear();
        self.suggesting = None;
        self.suggestion_task = None;
    }

    /// Reads the fields into the draft. Returns what is in a recipient field without being
    /// an address.
    fn read_fields(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        let mut invalid = Vec::new();
        let mut people = |input: &Entity<InputState>| {
            let parsed = parse_recipients(&input.read(cx).value());
            invalid.extend(parsed.invalid);
            parsed.people
        };
        self.draft.to = people(&self.to);
        self.draft.cc = people(&self.cc);
        self.draft.bcc = people(&self.bcc);
        self.draft.subject = self.subject.read(cx).value().to_string();
        self.draft.body = self.body.read(cx).value().to_string();
        invalid
    }

    fn on_field_event(
        &mut self,
        field: Field,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.notice = None;
                if !matches!(self.status, Status::Sending) {
                    self.status = Status::Edited;
                }
                if matches!(field, Field::To | Field::Cc | Field::Bcc) {
                    self.suggest(field, cx);
                }
                self.schedule_autosave(cx);
                cx.notify();
            }
            InputEvent::PressEnter {
                secondary: true, ..
            } => self.request_send(window, cx),
            // Enter in a one-line field takes the person offered, or moves on.
            InputEvent::PressEnter { .. } if field != Field::Body => {
                if !self.accept_suggestion(field, window, cx) {
                    self.step_field(1, window, cx);
                }
            }
            InputEvent::Blur if self.suggesting == Some(field) => {
                self.clear_suggestions();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Looks for people matching the recipient being typed in `field`.
    fn suggest(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(input) = self.input(field) else {
            return;
        };
        let value = input.read(cx).value();
        let typed = typed_entry(&value).to_owned();
        if typed.is_empty() {
            self.clear_suggestions();
            return;
        }
        let already: Vec<String> = parse_recipients(&value)
            .people
            .into_iter()
            .map(|person| person.address.to_lowercase())
            .collect();
        let search = self
            .state
            .update(cx, |state, cx| state.find_people(typed, cx));
        self.suggesting = Some(field);
        self.suggestion_task = Some(cx.spawn(async move |this, cx| {
            let found = search.await;
            _ = this.update(cx, |this, cx| {
                if this.suggesting != Some(field) {
                    return;
                }
                this.suggestions = found
                    .into_iter()
                    .filter(|person| !already.contains(&person.address.to_lowercase()))
                    .collect();
                cx.notify();
            });
        }));
    }

    /// Puts the first person offered in `field`. `false` when nobody is offered there.
    fn accept_suggestion(
        &mut self,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.suggesting != Some(field) || self.suggestions.is_empty() {
            return false;
        }
        let person = self.suggestions[0].clone();
        self.take_person(field, &person, window, cx);
        true
    }

    fn take_person(
        &mut self,
        field: Field,
        person: &Recipient,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self.input(field).cloned() else {
            return;
        };
        let value = with_person(&input.read(cx).value(), person);
        self.clear_suggestions();
        input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        // Setting the value asked for people again, for an entry that is now empty.
        self.clear_suggestions();
        self.status = Status::Edited;
        self.schedule_autosave(cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------------------
    // Files
    // -----------------------------------------------------------------------------------

    /// Attaches the files at `paths`. Folders and unreadable files are refused with a word.
    pub fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut refused = Vec::new();
        for path in paths {
            match DraftAttachment::from_path(&path) {
                Ok(file)
                    if self
                        .draft
                        .attachments
                        .iter()
                        .any(|other| other.path == file.path) => {}
                Ok(file) => self.draft.attachments.push(file),
                Err(_) => refused.push(path.display().to_string()),
            }
        }
        self.notice = (!refused.is_empty())
            .then(|| format!("{} : {}", t(Text::AttachmentUnreadable), refused.join(", ")));
        self.status = Status::Edited;
        self.schedule_autosave(cx);
        cx.notify();
    }

    pub fn remove_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.draft.attachments.len() {
            self.draft.attachments.remove(index);
            self.status = Status::Edited;
            self.schedule_autosave(cx);
            cx.notify();
        }
    }

    pub fn remove_last_attachment(&mut self, cx: &mut Context<Self>) {
        if let Some(last) = self.draft.attachments.len().checked_sub(1) {
            self.remove_attachment(last, cx);
        }
    }

    /// Asks the OS for files to attach.
    pub fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                _ = this.update(cx, |this, cx| this.add_files(paths, cx));
            }
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------
    // Saving, sending, closing
    // -----------------------------------------------------------------------------------

    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.close_held = false;
        self.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            _ = this.update(cx, |this, cx| this.run(Next::Save, cx));
        }));
    }

    /// Runs `next` now, or once the call in flight has ended. A close or a discard waiting
    /// is not replaced by a save.
    fn run(&mut self, next: Next, cx: &mut Context<Self>) {
        if self.busy {
            let waiting = self.next.unwrap_or(Next::Save);
            self.next = Some(if next == Next::Save { waiting } else { next });
            return;
        }
        self.autosave = None;
        self.read_fields(cx);
        let draft = self.draft.clone();
        match next {
            Next::Save | Next::Close if draft.is_blank() || self.status == Status::Clean => {
                // Nothing worth saving, or nothing new.
                if next == Next::Close {
                    self.finish(ComposeEvent::Closed, cx);
                }
            }
            Next::Save | Next::Close => {
                self.busy = true;
                self.status = Status::Saving;
                let saving = self
                    .state
                    .update(cx, |state, cx| state.save_draft(draft, cx));
                self.work = Some(cx.spawn(async move |this, cx| {
                    let outcome = saving.await;
                    _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match outcome {
                            Ok(saved) => {
                                this.take_saved(saved);
                                // What was typed during the save is saved by the next one.
                                if this.status == Status::Saving {
                                    this.status = Status::Saved;
                                }
                            }
                            Err(reason) => {
                                this.status = Status::NotSaved(reason);
                                if next == Next::Close && !this.close_held {
                                    this.notice = Some(t(Text::NotSavedYet).to_owned());
                                    this.close_held = true;
                                    if this.next == Some(Next::Close) {
                                        this.next = None;
                                    }
                                    cx.emit(ComposeEvent::Kept);
                                    this.run_next(cx);
                                    cx.notify();
                                    return;
                                }
                            }
                        }
                        if next == Next::Close && this.next.is_none() {
                            this.finish(ComposeEvent::Closed, cx);
                        } else {
                            this.run_next(cx);
                        }
                        cx.notify();
                    });
                }));
            }
            Next::Send => {
                self.busy = true;
                self.status = Status::Sending;
                let sending = self
                    .state
                    .update(cx, |state, cx| state.send_draft(draft, cx));
                self.work = Some(cx.spawn(async move |this, cx| {
                    let outcome = sending.await;
                    _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        this.next = None;
                        match outcome {
                            Ok((_, Ok(()))) => this.finish(ComposeEvent::Sent, cx),
                            // The draft may have been saved before the send failed: sending
                            // again goes on with that one.
                            Ok((saved, Err(error))) => {
                                this.take_saved(saved);
                                if matches!(error, EngineError::FilesLeftOut) {
                                    this.status = Status::Saved;
                                    this.notice = Some(t(Text::NotSentYet).to_owned());
                                } else {
                                    let reason = error.to_string();
                                    this.status = Status::NotSaved(reason.clone());
                                    this.notice = Some(reason);
                                }
                                this.state.update(cx, |state, cx| state.drafts_changed(cx));
                                cx.emit(ComposeEvent::Kept);
                            }
                            Err(reason) => {
                                this.status = Status::NotSaved(reason.clone());
                                this.notice = Some(reason);
                                cx.emit(ComposeEvent::Kept);
                            }
                        }
                        cx.notify();
                    });
                }));
            }
            Next::Discard => {
                self.busy = true;
                let discarding = self
                    .state
                    .update(cx, |state, cx| state.discard_draft(draft, cx));
                self.work = Some(cx.spawn(async move |this, cx| {
                    let outcome = discarding.await;
                    _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        this.next = None;
                        match outcome {
                            Ok(()) => this.finish(ComposeEvent::Closed, cx),
                            Err(reason) => {
                                this.status = Status::NotSaved(reason.clone());
                                this.notice = Some(reason);
                                cx.emit(ComposeEvent::Kept);
                            }
                        }
                        cx.notify();
                    });
                }));
            }
        }
        cx.notify();
    }

    /// Keeps what the server said of the draft. The text is the one in the fields.
    fn take_saved(&mut self, saved: Draft) {
        self.draft.remote_id = saved.remote_id;
        self.draft.change_key = saved.change_key;
        self.draft.carried = saved.carried;
        self.draft.files_left_out = saved.files_left_out;
    }

    fn run_next(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.next.take() {
            self.run(next, cx);
        }
    }

    fn finish(&mut self, event: ComposeEvent, cx: &mut Context<Self>) {
        self.autosave = None;
        self.state.update(cx, |state, cx| state.drafts_changed(cx));
        cx.emit(event);
    }

    /// Closes the pane. What was written stays in the Drafts folder. When it cannot be saved
    /// there, the pane stays and says so; closing again gives it up.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.run(Next::Close, cx);
    }

    /// Closes the pane and throws the draft away, on the server too.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.run(Next::Discard, cx);
    }

    /// Checks the message, then asks the user whether to send it. Nothing leaves before
    /// the answer.
    pub fn request_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status == Status::Sending {
            return;
        }
        if !self.state.read(cx).may(WriteKind::Send) {
            // Drafts may be written on this mailbox, but nothing may leave it yet.
            self.notice = Some(t(Text::ReadOnlyNotice).to_owned());
            cx.notify();
            return;
        }
        let invalid = self.read_fields(cx);
        if !self.draft.attachments.is_empty() && !self.state.read(cx).may(WriteKind::Attachments) {
            // Files may not go through this mailbox yet: the message is not sent without them.
            self.notice = Some(t(Text::FilesNotYetNotice).to_owned());
            cx.notify();
            return;
        }
        let problems = self.draft.problems();
        let mut blocking: Vec<String> = invalid
            .iter()
            .map(|entry| problem_text(&Problem::InvalidAddress(entry.clone())))
            .collect();
        blocking.extend(
            problems
                .iter()
                .filter(|problem| problem.is_blocking())
                .map(problem_text),
        );
        if !blocking.is_empty() {
            self.notice = Some(blocking.join(" "));
            cx.notify();
            return;
        }
        self.notice = None;
        let everyone: Vec<&Recipient> = self
            .draft
            .to
            .iter()
            .chain(&self.draft.cc)
            .chain(&self.draft.bcc)
            .collect();
        let mut names: Vec<&str> = everyone
            .iter()
            .take(4)
            .map(|person| person.label())
            .collect();
        let more = everyone.len().saturating_sub(names.len());
        let extra = format!("+{more}");
        if more > 0 {
            names.push(&extra);
        }
        let mut description = format!("{} {}.", t(Text::ConfirmSendTo), names.join(", "));
        if let Some(sender) = self.state.read(cx).sender_to_show() {
            description = format!("{description} {}: {sender}.", t(Text::From));
        }
        for warning in problems.iter().filter(|problem| !problem.is_blocking()) {
            description.push(' ');
            description.push_str(&problem_text(warning));
        }
        if self.draft.files_left_out {
            description.push(' ');
            description.push_str(t(Text::FilesLeftOut));
        }
        let description = SharedString::from(description);
        let owner = cx.entity().downgrade();
        // The dialog takes the focus: it goes back where it was, whatever the answer, once
        // the dialog has let go of it.
        let refocus = |owner: gpui_kit::WeakEntity<Self>,
                       field: Field,
                       window: &mut Window,
                       cx: &mut gpui_kit::App| {
            window.defer(cx, move |window, cx| {
                _ = owner.update(cx, |this, cx| this.focus_field(field, window, cx));
            });
        };
        let field = self.focused_field(window, cx).unwrap_or(Field::Body);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (confirmed, declined) = (owner.clone(), owner.clone());
            alert
                .title(t(Text::ConfirmSendTitle))
                .description(description.clone())
                .confirm()
                .ok_text(t(Text::Send))
                .cancel_text(t(Text::Cancel))
                .on_ok(move |_, window, cx| {
                    _ = confirmed.update(cx, |this, cx| this.run(Next::Send, cx));
                    refocus(confirmed.clone(), field, window, cx);
                    true
                })
                .on_cancel(move |_, window, cx| {
                    refocus(declined.clone(), field, window, cx);
                    true
                })
        });
        cx.notify();
    }

    // -----------------------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------------------

    fn title(&self) -> &'static str {
        match self.draft.kind {
            ComposeKind::New => t(Text::NewMessage),
            ComposeKind::Reply | ComposeKind::ReplyAll => t(Text::ReplyTitle),
            ComposeKind::Forward => t(Text::ForwardTitle),
        }
    }

    fn render_field(
        &self,
        field: Field,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let input = self.input(field).expect("a one-line field").clone();
        let offered = if self.suggesting == Some(field) {
            self.suggestions.clone()
        } else {
            Vec::new()
        };
        v_flex()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&input).small().bordered(false)),
                    ),
            )
            .when(!offered.is_empty(), |column| {
                column.child(
                    v_flex()
                        .ml(px(72.))
                        .mb_1()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .children(offered.into_iter().enumerate().map(|(index, person)| {
                            let picked = person.clone();
                            h_flex()
                                .id(("person", index))
                                .px_2()
                                .py_1()
                                .gap_2()
                                .text_sm()
                                .when(index == 0, |row| row.bg(cx.theme().accent))
                                .hover(|row| row.bg(cx.theme().accent))
                                .child(person.label().to_owned())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(person.address.clone()),
                                )
                                .when(index == 0, |row| {
                                    row.child(div().flex_1()).child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Tab"),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.take_person(field, &picked, window, cx);
                                }))
                        })),
                )
            })
    }

    fn render_attachments(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.draft.attachments_size();
        let over = total > ATTACHMENTS_LIMIT;
        h_flex()
            .flex_wrap()
            .gap_2()
            // The files of a forwarded message go with it. They are the server's copies:
            // nothing here takes them out.
            .children(self.draft.carried.iter().map(|file| {
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .child(Icon::new(gpui_kit::assets::IconName::Paperclip).xsmall())
                    .child(file.name.clone())
                    .child(div().text_color(cx.theme().muted_foreground).child(format!(
                        "{} · {}",
                        format_size(file.size),
                        t(Text::CarriedFile)
                    )))
            }))
            .children(
                self.draft
                    .attachments
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        h_flex()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .child(Icon::new(gpui_kit::assets::IconName::Paperclip).xsmall())
                            .child(file.name.clone())
                            .child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format_size(file.size)),
                            )
                            .child(
                                Button::new(("remove-file", index))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(gpui_kit::assets::IconName::X))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_attachment(index, cx);
                                    })),
                            )
                    }),
            )
            .when(!self.draft.attachments.is_empty(), |files| {
                files.child(
                    div()
                        .text_xs()
                        .text_color(if over {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(format!(
                            "{} / {} {}",
                            format_size(total),
                            t(Text::Limit),
                            format_size(ATTACHMENTS_LIMIT)
                        )),
                )
            })
    }
}

impl Render for ComposeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (status, status_color) = match &self.status {
            Status::Clean => (String::new(), muted),
            Status::Edited => (t(Text::DraftEdited).to_owned(), muted),
            Status::Saving => (t(Text::DraftSaving).to_owned(), muted),
            Status::Saved => (t(Text::DraftSaved).to_owned(), muted),
            Status::NotSaved(reason) => (
                format!("{} : {reason}", t(Text::DraftNotSaved)),
                cx.theme().danger,
            ),
            Status::Sending => (t(Text::Sending).to_owned(), muted),
        };
        let sending = self.status == Status::Sending;
        let sender = self.state.read(cx).sender_to_show().map(str::to_owned);
        v_flex()
            .id("compose")
            .key_context(keymap::COMPOSE_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            // Tab walks the fields, and takes the person offered on the way. The text
            // itself keeps Tab for its lists.
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                let Some(field) = this.focused_field(window, cx).filter(|f| *f != Field::Body)
                else {
                    return;
                };
                if !this.accept_suggestion(field, window, cx) {
                    this.step_field(1, window, cx);
                }
                cx.stop_propagation();
            }))
            // Shift+Tab walks back, from the text too: it is the way out of it.
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.step_field(-1, window, cx);
                cx.stop_propagation();
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_files(paths.paths().to_vec(), cx);
            }))
            .child(
                h_flex()
                    .flex_none()
                    .h(px(40.))
                    .px_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title()),
                    )
                    .child(div().text_xs().text_color(status_color).child(status))
                    .child(div().flex_1())
                    .child(
                        Button::new("attach")
                            .ghost()
                            .small()
                            .icon(Icon::new(gpui_kit::assets::IconName::Paperclip))
                            .tooltip(t(Text::Attach))
                            .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
                    )
                    .when(!self.show_bcc, |bar| {
                        bar.child(
                            Button::new("show-bcc")
                                .ghost()
                                .small()
                                .label(t(Text::Bcc))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_bcc = true;
                                    this.focus_field(Field::Bcc, window, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("discard")
                            .ghost()
                            .small()
                            .label(t(Text::Discard))
                            .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                    )
                    .child(
                        Button::new("send")
                            .primary()
                            .small()
                            .label(t(Text::Send))
                            .disabled(sending)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_send(window, cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when_some(sender, |fields, sender| {
                        fields.child(
                            h_flex()
                                .id("compose-from")
                                .test_support()
                                .gap_2()
                                .py_1()
                                .child(
                                    div()
                                        .w(px(64.))
                                        .flex_none()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(t(Text::From)),
                                )
                                .child(div().px_2().text_sm().child(sender)),
                        )
                    })
                    .child(self.render_field(Field::To, t(Text::To), cx))
                    .child(self.render_field(Field::Cc, t(Text::Cc), cx))
                    .when(self.show_bcc, |fields| {
                        fields.child(self.render_field(Field::Bcc, t(Text::Bcc), cx))
                    })
                    .child(self.render_field(Field::Subject, t(Text::Subject), cx))
                    .when(
                        !(self.draft.attachments.is_empty() && self.draft.carried.is_empty()),
                        |fields| fields.child(self.render_attachments(cx)),
                    )
                    .when(self.draft.files_left_out, |fields| {
                        fields.child(
                            div()
                                .id("compose-files-left-out")
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(t(Text::FilesLeftOut)),
                        )
                    })
                    .when_some(self.notice.clone(), |fields, notice| {
                        fields.child(
                            div()
                                .id("compose-notice")
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(notice),
                        )
                    }),
            )
            .child(
                v_flex()
                    .id("compose-text")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .child(Textarea::new(&self.body).bordered(false))
                    .when_some(self.draft.quote.clone(), |text, quote| {
                        text.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(t(Text::QuotedBelow)),
                        )
                        .child(
                            div()
                                .text_color(muted)
                                .child(TextView::html("compose-quote", quote).selectable(true)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "{} · {}: {} · {}",
                        t(Text::ComposeHintFields),
                        if cfg!(target_os = "macos") {
                            "Cmd+Enter"
                        } else {
                            "Ctrl+Enter"
                        },
                        t(Text::ComposeHintSend),
                        t(Text::ComposeHintClose)
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_being_typed_is_what_follows_the_last_separator() {
        assert_eq!(typed_entry("ada"), "ada");
        assert_eq!(typed_entry("Ada <ada@example.com>, al"), "al");
        assert_eq!(typed_entry("ada@example.com; "), "");
        assert_eq!(typed_entry(""), "");
    }

    #[test]
    fn a_person_taken_replaces_the_entry_being_typed() {
        let ada = Recipient::new("Ada Lovelace", "ada@example.com");
        assert_eq!(with_person("ad", &ada), "Ada Lovelace <ada@example.com>, ");
        assert_eq!(
            with_person("alan@example.com,  ad", &ada),
            "alan@example.com, Ada Lovelace <ada@example.com>, "
        );
        assert_eq!(
            with_person("alan@example.com;ad", &ada),
            "alan@example.com; Ada Lovelace <ada@example.com>, "
        );
    }
}

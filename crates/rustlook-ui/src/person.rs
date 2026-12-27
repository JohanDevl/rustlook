//! The card of a person of the open message: who they are, what the mailbox and the directory
//! know of them, and what to do with their address.
//!
//! The card opens at once with what the message says. The rest is asked from the server and
//! comes in when it is there.
//!
//! It is a dialog, not a popover: the web view that draws the message is a native view laid
//! over the window, which would cover a popover. It leaves the screen for a dialog.

use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use rustlook_core::source::{Detail, DetailKind};
use rustlook_core::store::Recipient;

use crate::i18n::{Text, t};
use crate::state::PersonDetails;
use crate::workspace::Workspace;

/// Opens the card of `person` over the window.
pub fn open(
    workspace: &Workspace,
    person: Recipient,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let state = workspace.state().clone();
    if person.address.contains('@') {
        state.update(cx, |state, cx| {
            state.want_person_details(&person.address, cx);
        });
    }
    let owner = cx.entity().downgrade();
    window.open_dialog(cx, move |dialog, _, _| {
        let (person, state, owner) = (person.clone(), state.clone(), owner.clone());
        dialog.w(px(460.)).content(move |content, _, cx| {
            // Some senders and groups come with a name only: there is nothing to write to.
            let reachable = person.address.contains('@');
            let named = person.label() != person.address;
            let (to, owner) = (person.clone(), owner.clone());
            // Read each time the card is drawn: both may come after it opened.
            let photo = state.read(cx).photo(&person.address);
            let details = state.read(cx).person_details(&person.address).cloned();
            content.child(
                v_flex()
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_3()
                            // Clear of the button that closes the card.
                            .pr_6()
                            .child(
                                div().flex_none().child(
                                    Avatar::new()
                                        .name(person.label().to_owned())
                                        .when_some(photo, |avatar, photo| avatar.src(photo)),
                                ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(person.label().to_owned()),
                                    )
                                    .when(named, |texts| {
                                        texts.child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(person.address.clone()),
                                        )
                                    }),
                            ),
                    )
                    .when_some(details, |card, details| match details {
                        PersonDetails::Loading => card.child(note(Text::PersonLoading, cx)),
                        PersonDetails::Failed => card.child(note(Text::PersonFailed, cx)),
                        PersonDetails::Ready(details) if details.is_empty() => card,
                        PersonDetails::Ready(details) => card.child(render_details(&details, cx)),
                    })
                    .when(reachable, |card| {
                        card.child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("person-write")
                                        .primary()
                                        .small()
                                        .icon(Icon::new(gpui_kit::assets::IconName::Mail))
                                        .label(t(Text::NewMessage))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            _ = owner.update(cx, |workspace, cx| {
                                                workspace.write_to(to.clone(), window, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Clipboard::new("person-copy")
                                        .small()
                                        .label(t(Text::CopyAddress))
                                        .value(person.address.clone()),
                                ),
                        )
                    }),
            )
        })
    });
}

fn note(text: Text, cx: &App) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(t(text))
}

/// One line per thing known, each with a button to copy it.
fn render_details(details: &[Detail], cx: &App) -> impl IntoElement {
    v_flex()
        .gap_1()
        .text_sm()
        .children(details.iter().enumerate().map(|(index, detail)| {
            h_flex()
                .gap_2()
                .items_start()
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .text_color(cx.theme().muted_foreground)
                        .child(t(title(detail.kind))),
                )
                .child(div().flex_1().min_w_0().child(detail.value.clone()))
                .child(
                    div().flex_none().child(
                        Clipboard::new(("person-detail", index)).value(detail.value.clone()),
                    ),
                )
        }))
}

fn title(kind: DetailKind) -> Text {
    match kind {
        DetailKind::JobTitle => Text::JobTitle,
        DetailKind::Department => Text::Department,
        DetailKind::Company => Text::Company,
        DetailKind::Manager => Text::Manager,
        DetailKind::Assistant => Text::Assistant,
        DetailKind::Office => Text::Office,
        DetailKind::WorkPhone => Text::WorkPhone,
        DetailKind::MobilePhone => Text::MobilePhone,
        DetailKind::HomePhone => Text::HomePhone,
        DetailKind::OtherPhone => Text::OtherPhone,
        DetailKind::Fax => Text::Fax,
        DetailKind::Email => Text::OtherEmail,
        DetailKind::Chat => Text::Chat,
        DetailKind::WorkAddress => Text::WorkAddress,
        DetailKind::HomeAddress => Text::HomeAddress,
        DetailKind::OtherAddress => Text::PostalAddress,
        DetailKind::Website => Text::Website,
    }
}

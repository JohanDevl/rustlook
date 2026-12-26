//! The card of a person of the open message: who they are, and what to do with their address.
//!
//! It is a dialog, not a popover: the web view that draws the message is a native view laid
//! over the window, which would cover a popover. It leaves the screen for a dialog.

use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, FontWeight, ParentElement as _, Styled as _, Window, div, px};
use rustlook_core::store::Recipient;

use crate::i18n::{Text, t};
use crate::workspace::Workspace;

/// Opens the card of `person` over the window.
pub fn open(
    workspace: &Workspace,
    person: Recipient,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let photo = workspace.state().read(cx).photo(&person.address);
    let owner = cx.entity().downgrade();
    window.open_dialog(cx, move |dialog, _, _| {
        let (person, photo, owner) = (person.clone(), photo.clone(), owner.clone());
        dialog.w(px(420.)).content(move |content, _, cx| {
            // Some senders and groups come with a name only: there is nothing to write to.
            let reachable = person.address.contains('@');
            let named = person.label() != person.address;
            let (to, owner) = (person.clone(), owner.clone());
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
                                        .when_some(photo.clone(), |avatar, photo| {
                                            avatar.src(photo)
                                        }),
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

//! The settings window: those of Rustlook itself, then those of the mailbox, which it
//! shares with Outlook on the web.
//!
//! A setting of Rustlook is saved to `config.toml` and applied as it is changed. One of the
//! mailbox is sent to the server when the user saves, as in Outlook.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::group_box::GroupBoxVariant;
use gpui_kit::component::setting::{SettingItem, Settings, SettingsState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, button::Button, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use rustlook_core::config::{self, RemotePictures, UpdateChannel};

use crate::i18n::{Text, t};
use crate::state::{AppState, Saved};
use crate::updates::Status;
use crate::workspace::Workspace;

mod agents;
mod browser;
mod catalogue;
pub(crate) mod fields;
mod outlook;
mod preferences;

const SAVE_BAR: f32 = 48.;

/// The choices for pictures from the web, in the order they are shown.
pub const REMOTE_PICTURES: [RemotePictures; 3] = [
    RemotePictures::Organization,
    RemotePictures::Ask,
    RemotePictures::Always,
];

/// The choices of theme, in the order they are shown.
pub const THEMES: [config::Theme; 3] = [
    config::Theme::System,
    config::Theme::Light,
    config::Theme::Dark,
];

/// The channels of updates, in the order they are shown.
pub const CHANNELS: [UpdateChannel; 2] = [UpdateChannel::Stable, UpdateChannel::Nightly];

fn remote_label(policy: RemotePictures) -> Text {
    match policy {
        RemotePictures::Always => Text::RemotePicturesAlways,
        RemotePictures::Organization => Text::RemotePicturesOrganization,
        RemotePictures::Ask => Text::RemotePicturesAsk,
    }
}

fn theme_label(theme: config::Theme) -> Text {
    match theme {
        config::Theme::System => Text::ThemeSystem,
        config::Theme::Light => Text::ThemeLight,
        config::Theme::Dark => Text::ThemeDark,
    }
}

fn channel_label(channel: UpdateChannel) -> Text {
    match channel {
        UpdateChannel::Stable => Text::ChannelStable,
        UpdateChannel::Nightly => Text::ChannelNightly,
    }
}

/// Shows `theme` in the window.
pub fn apply_theme(theme: config::Theme, window: &mut Window, cx: &mut App) {
    match theme {
        config::Theme::System => Theme::sync_system_appearance(Some(window), cx),
        config::Theme::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        config::Theme::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
}

/// What the settings say of the update. The button of the status bar acts on it.
pub(crate) fn update_status(status: &Status) -> String {
    match status {
        Status::Unknown => String::new(),
        Status::Checking => t(Text::UpdateChecking).to_owned(),
        Status::UpToDate => t(Text::UpdateNone).to_owned(),
        Status::Available(offer) => format!("{} {}", t(Text::UpdateAvailable), offer.name()),
        Status::Downloading { offer, percent } => {
            format!(
                "{} {} ({percent} %)",
                t(Text::UpdateDownloading),
                offer.name()
            )
        }
        Status::Installing(offer) => format!("{} {}…", t(Text::UpdateInstalling), offer.name()),
        Status::Installed(offer) => format!("{} {}", t(Text::UpdateInstalled), offer.name()),
        Status::Failed { reason, offer } => {
            let what = match offer {
                Some(_) => Text::UpdateFailed,
                None => Text::UpdateCheckFailed,
            };
            format!("{}: {reason}", t(what))
        }
    }
}

/// Lets the search find `item` by the names of the page and the group it is on, too.
fn also_named(
    mut item: SettingItem,
    names: impl IntoIterator<Item = impl Into<SharedString>>,
) -> SettingItem {
    let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) = &mut item;
    keywords.extend(names.into_iter().map(Into::into));
    item
}

/// What there is to save, how the last save went, and the buttons.
fn save_bar(state: &Entity<AppState>, cx: &App) -> impl IntoElement + use<> {
    let settings = state.read(cx).outlook();
    let edits = settings.edits().len();
    let saving = settings.is_saving();
    let muted = cx.theme().muted_foreground;
    let (text, color) = match settings.saved() {
        _ if saving => (t(Text::SettingsSaving).to_owned(), muted),
        Some(Saved::Failed(reason)) => (
            format!("{}: {reason}", t(Text::SettingsNotSaved)),
            cx.theme().danger,
        ),
        Some(Saved::Changed(keys)) => {
            let titles: Vec<&str> = keys.iter().map(|key| catalogue::title(*key)).collect();
            (
                format!("{}: {}", t(Text::SettingsNotKept), titles.join(", ")),
                cx.theme().warning,
            )
        }
        _ if edits > 0 => (format!("{}: {edits}", t(Text::SettingsUnsaved)), muted),
        Some(Saved::Kept) => (t(Text::SettingsKept).to_owned(), muted),
        None => (String::new(), muted),
    };
    let (discard, save) = (state.clone(), state.clone());
    h_flex()
        .h(px(SAVE_BAR))
        .px_4()
        .gap_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_sm()
                .text_color(color)
                .child(text),
        )
        .when(edits > 0, |bar| {
            bar.child(
                Button::new("settings-discard")
                    .small()
                    .outline()
                    .label(t(Text::Cancel))
                    .disabled(saving)
                    .on_click(move |_, _, cx| {
                        discard.update(cx, |state, cx| state.discard_settings(cx));
                    }),
            )
            .child(
                Button::new("settings-save")
                    .small()
                    .primary()
                    .label(t(Text::SettingsSave))
                    .disabled(saving)
                    .on_click(move |_, window, cx| save_edits(&save, window, cx)),
            )
        })
}

/// Saves what was changed. Automatic replies write to other people: they are confirmed.
fn save_edits(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    if !state.read(cx).outlook().sends_replies() {
        state.update(cx, |state, cx| state.save_settings(cx));
        return;
    }
    let state = state.clone();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let state = state.clone();
        alert
            .title(t(Text::RepliesConfirmTitle))
            .description(t(Text::RepliesConfirmHelp))
            .confirm()
            .ok_text(t(Text::RepliesConfirm))
            .cancel_text(t(Text::Cancel))
            .on_ok(move |_, _, cx| {
                state.update(cx, |state, cx| state.save_settings(cx));
                true
            })
    });
}

/// Whether the window may close: not over changes that were not saved, before asking.
fn may_close(state: &Entity<AppState>, window: &mut Window, cx: &mut App) -> bool {
    if state.read(cx).outlook().edits().is_empty() {
        return true;
    }
    let state = state.clone();
    window.defer(cx, move |window, cx| {
        window.open_alert_dialog(cx, move |alert, _, _| {
            let state = state.clone();
            alert
                .title(t(Text::SettingsLeaveTitle))
                .description(t(Text::SettingsLeaveHelp))
                .confirm()
                .ok_text(t(Text::SettingsLeave))
                .cancel_text(t(Text::Cancel))
                .on_ok(move |_, window, cx| {
                    state.update(cx, |state, cx| state.discard_settings(cx));
                    window.defer(cx, |window, cx| window.close_all_dialogs(cx));
                    true
                })
        });
    });
    false
}

/// Opens the settings over the window.
pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let state = workspace.state().clone();
    let mailboxes = workspace.mailboxes().clone();
    let owner = cx.entity().downgrade();
    // What another device changed since shows as soon as it is read.
    state.update(cx, |state, cx| state.read_settings(cx));
    let first = mailboxes.read(cx).first().clone();
    first.update(cx, |state, cx| state.look_at_clients(cx));
    let place = cx.new(|cx| SettingsState::new(window, cx));
    let search = place.clone();
    let browsers = cx.new(|_| browser::Browsers::find());
    window.open_dialog(cx, move |dialog, window, _| {
        let (state, owner, place) = (state.clone(), owner.clone(), place.clone());
        let (browsers, mailboxes) = (browsers.clone(), mailboxes.clone());
        let closing = state.clone();
        let height = (window.viewport_size().height - px(150.)).clamp(px(320.), px(720.));
        dialog
            .title(t(Text::Settings))
            .w(px(1040.))
            .margin_top(px(48.))
            .on_cancel(move |_, window, cx| may_close(&closing, window, cx))
            .content(move |body, _, cx| {
                let settings = Settings::new("settings")
                    .state(&place)
                    .sidebar_width(px(270.))
                    .with_group_variant(GroupBoxVariant::Outline)
                    .section(preferences::section(
                        &state, &mailboxes, &owner, &browsers, cx,
                    ));
                let settings = outlook::sections(&state, cx)
                    .into_iter()
                    .fold(settings, Settings::section);
                body.child(
                    v_flex()
                        .h(height)
                        .child(div().flex_1().overflow_hidden().child(settings))
                        .child(save_bar(&state, cx)),
                )
            })
    });
    // The keyboard starts in the search box.
    window.defer(cx, move |window, cx| {
        let focus = search.focus_handle(cx);
        window.focus(&focus, cx);
    });
}

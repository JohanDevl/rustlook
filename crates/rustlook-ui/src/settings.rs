//! The settings window: what most people change without opening `config.toml`. Each
//! change is saved to the file and applied at once.

use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _, button::Button, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, FontWeight, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use rustlook_core::config::{self, RemotePictures, UpdateChannel};

use crate::i18n::{Text, t};
use crate::state::AppState;
use crate::updates::{Status, Updates};
use crate::workspace::Workspace;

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

fn section(title: Text, cx: &App) -> impl IntoElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(t(title))
}

fn help(text: Text, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(t(text))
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

/// The version that runs, the channel, and when to look for a newer one.
fn update_settings(
    state: &Entity<AppState>,
    updates: &Entity<Updates>,
    cx: &App,
) -> impl IntoElement {
    let settings = state.read(cx).config().updates.clone();
    let current = updates.read(cx);
    let status = update_status(current.status());
    let channels = {
        let state = state.clone();
        RadioGroup::vertical("settings-update-channel")
            .children(CHANNELS.iter().enumerate().map(|(index, channel)| {
                Radio::new(("update-channel", index)).label(t(channel_label(*channel)))
            }))
            .selected_index(CHANNELS.iter().position(|it| *it == settings.channel))
            .on_click(move |index, _, cx| {
                if let Some(channel) = CHANNELS.get(*index).copied() {
                    state.update(cx, |state, cx| state.set_update_channel(channel, cx));
                }
            })
    };
    let automatic = {
        let state = state.clone();
        Switch::new("settings-update-check")
            .checked(settings.check)
            .label(t(Text::UpdateCheckAutomatically))
            .on_click(move |check, _, cx| {
                state.update(cx, |state, cx| state.set_update_check(*check, cx));
            })
    };
    let check_now = {
        let updates = updates.clone();
        Button::new("settings-update-now")
            .xsmall()
            .label(t(Text::UpdateCheckNow))
            .on_click(move |_, _, cx| updates.update(cx, |updates, cx| updates.check(cx)))
    };
    v_flex()
        .gap_2()
        .child(help(Text::UpdatesHelp, cx))
        .child(channels)
        .child(help(Text::ChannelHelp, cx))
        .child(automatic)
        .child(
            h_flex()
                .gap_2()
                .text_xs()
                .child(format!("{} {}", t(Text::UpdateRunning), current.running()))
                .child(check_now),
        )
        .when(!status.is_empty(), |section| {
            section.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status),
            )
        })
}

/// The content of the window, read from the state each time it is drawn.
fn content(
    state: &Entity<AppState>,
    workspace: &gpui_kit::WeakEntity<Workspace>,
    cx: &App,
) -> impl IntoElement {
    let current = state.read(cx);
    let remote = current.config().images.remote;
    let theme = current.config().general.theme;
    let grouped = current.by_conversation;

    let pictures = {
        let state = state.clone();
        RadioGroup::vertical("settings-remote-pictures")
            .children(REMOTE_PICTURES.iter().enumerate().map(|(index, policy)| {
                Radio::new(("remote-pictures", index)).label(t(remote_label(*policy)))
            }))
            .selected_index(REMOTE_PICTURES.iter().position(|policy| *policy == remote))
            .on_click(move |index, _, cx| {
                if let Some(policy) = REMOTE_PICTURES.get(*index).copied() {
                    state.update(cx, |state, cx| state.set_remote_pictures(policy, cx));
                }
            })
    };
    let themes =
        {
            let state = state.clone();
            let workspace = workspace.clone();
            RadioGroup::horizontal("settings-theme")
                .children(THEMES.iter().enumerate().map(|(index, theme)| {
                    Radio::new(("theme", index)).label(t(theme_label(*theme)))
                }))
                .selected_index(THEMES.iter().position(|choice| *choice == theme))
                .on_click(move |index, window, cx| {
                    if let Some(theme) = THEMES.get(*index).copied() {
                        state.update(cx, |state, cx| state.set_theme(theme, cx));
                        apply_theme(theme, window, cx);
                        // The message drawn by the web view follows.
                        _ = workspace.update(cx, |workspace, cx| workspace.tell_appearance(cx));
                    }
                })
        };
    let conversations = {
        let state = state.clone();
        Switch::new("settings-conversations")
            .checked(grouped)
            .label(t(Text::GroupConversations))
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| state.toggle_conversations(cx));
            })
    };

    v_flex()
        .gap_5()
        .pb_2()
        .child(
            v_flex()
                .gap_2()
                .child(section(Text::RemotePicturesTitle, cx))
                .child(help(Text::RemotePicturesHelp, cx))
                .child(pictures)
                .child(help(Text::RemotePicturesAskHelp, cx)),
        )
        .child(
            v_flex()
                .gap_2()
                .child(section(Text::AppearanceTitle, cx))
                .child(themes),
        )
        .child(
            v_flex()
                .gap_2()
                .child(section(Text::ListTitle, cx))
                .child(conversations),
        )
        .child(
            v_flex()
                .gap_2()
                .child(section(Text::UpdatesTitle, cx))
                .child(match current.updates() {
                    Some(updates) => update_settings(state, updates, cx).into_any_element(),
                    None => help(Text::UpdatesNotHere, cx).into_any_element(),
                }),
        )
        .child(help(Text::SettingsSaved, cx))
}

/// Opens the settings over the window.
pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let state = workspace.state().clone();
    let owner = cx.entity().downgrade();
    window.open_dialog(cx, move |dialog, _, _| {
        let state = state.clone();
        let owner = owner.clone();
        dialog
            .title(t(Text::Settings))
            .w(px(520.))
            .content(move |body, _, cx| body.child(content(&state, &owner, cx)))
    });
}

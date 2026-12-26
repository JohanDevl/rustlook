//! The pages of the settings of Rustlook itself. Each change is saved to `config.toml` as
//! it is made.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, SettingSection,
};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, Axis, Entity, ParentElement as _, SharedString, Styled as _, WeakEntity, div, px,
};
use rustlook_core::config::{self, EngineKind, Language, MailView, Write};
use rustlook_core::owa_source;

use super::fields::{self, TextField};
use super::{CHANNELS, REMOTE_PICTURES, THEMES, channel_label, remote_label, theme_label};
use crate::i18n::{self, Text, t};
use crate::keymap;
use crate::shell;
use crate::state::AppState;
use crate::updates::Updates;
use crate::workspace::Workspace;

pub fn section(
    state: &Entity<AppState>,
    workspace: &WeakEntity<Workspace>,
    cx: &App,
) -> SettingSection {
    SettingSection::new(t(Text::PreferencesTitle)).pages([
        appearance(state, workspace, cx),
        reading(state),
        permissions(state, cx),
        synchronization(state),
        connection(state),
        keys(state),
        updates(state, cx),
    ])
}

fn page(title: Text, help: Text, icon: IconName) -> SettingPage {
    SettingPage::new(t(title))
        .description(t(help))
        .icon(Icon::new(icon))
        .resettable(false)
}

/// The settings of the page called `title`, which the search finds by that name too.
fn on_page(
    title: Text,
    items: impl IntoIterator<Item = SettingItem>,
) -> impl Iterator<Item = SettingItem> {
    items
        .into_iter()
        .map(move |item| super::also_named(item, [t(title)]))
}

/// A choice between some values, by their place in `values`.
fn choice<T: Copy + PartialEq + 'static>(
    title: Text,
    values: &'static [T],
    label: fn(T) -> Text,
    read: impl Fn(&App) -> T + 'static,
    write: impl Fn(T, &mut App) + 'static,
) -> SettingItem {
    let options = values
        .iter()
        .enumerate()
        .map(|(index, value)| (index.to_string().into(), t(label(*value)).into()))
        .collect();
    SettingItem::new(
        t(title),
        SettingField::<SharedString>::dropdown(
            options,
            move |cx| {
                let current = read(cx);
                let index = values.iter().position(|value| *value == current);
                index.unwrap_or_default().to_string().into()
            },
            move |chosen, cx| {
                if let Some(value) = chosen.parse().ok().and_then(|it: usize| values.get(it)) {
                    write(*value, cx);
                }
            },
        ),
    )
}

fn number(
    title: Text,
    range: std::ops::RangeInclusive<u32>,
    step: u32,
    read: impl Fn(&App) -> f64 + 'static,
    write: impl Fn(f64, &mut App) + 'static,
) -> SettingItem {
    SettingItem::new(
        t(title),
        SettingField::number_input(
            NumberFieldOptions {
                min: f64::from(*range.start()),
                max: f64::from(*range.end()),
                step: f64::from(step),
            },
            read,
            write,
        ),
    )
}

fn language_label(language: Language) -> Text {
    match language {
        Language::Auto => Text::LanguageAuto,
        Language::En => Text::LanguageEnglish,
        Language::Fr => Text::LanguageFrench,
    }
}

/// Shows the theme and the size of the text the settings ask for.
fn show_look(state: &Entity<AppState>, workspace: &WeakEntity<Workspace>, cx: &mut App) {
    let general = state.read(cx).config().general.clone();
    crate::theme::apply(general.theme, general.font_size, cx);
    // The message drawn by the web view follows.
    _ = workspace.update(cx, |workspace, cx| workspace.tell_appearance(cx));
    cx.refresh_windows();
}

fn appearance(
    state: &Entity<AppState>,
    workspace: &WeakEntity<Workspace>,
    cx: &App,
) -> SettingPage {
    const LANGUAGES: &[Language] = &[Language::Auto, Language::En, Language::Fr];
    let theme = {
        let (read, write, workspace) = (state.clone(), state.clone(), workspace.clone());
        choice(
            Text::ThemeTitle,
            &THEMES,
            theme_label,
            move |cx| read.read(cx).config().general.theme,
            move |theme, cx| {
                write.update(cx, |state, cx| state.set_theme(theme, cx));
                show_look(&write, &workspace, cx);
            },
        )
    };
    let language = {
        let (read, write) = (state.clone(), state.clone());
        choice(
            Text::LanguageTitle,
            LANGUAGES,
            language_label,
            move |cx| read.read(cx).config().general.language,
            move |language, cx| {
                let locale = sys_locale::get_locale();
                i18n::set_language(i18n::resolve(language, locale.as_deref()));
                write.update(cx, |state, cx| state.set_language(language, cx));
                cx.refresh_windows();
            },
        )
    };
    let font_size = {
        let (read, write, workspace) = (state.clone(), state.clone(), workspace.clone());
        number(
            Text::FontSizeTitle,
            9..=32,
            1,
            move |cx| f64::from(read.read(cx).config().general.font_size),
            move |size, cx| {
                write.update(cx, |state, cx| state.set_font_size(size as f32, cx));
                show_look(&write, &workspace, cx);
            },
        )
    };
    let close_to_tray = {
        let (read, write) = (state.clone(), state.clone());
        SettingItem::new(
            t(Text::CloseToTray),
            SettingField::switch(
                move |cx| read.read(cx).config().general.close_to_tray,
                move |stay, cx| write.update(cx, |state, cx| state.set_close_to_tray(stay, cx)),
            ),
        )
        .description(t(if shell::has_tray(cx) {
            Text::CloseToTrayHelp
        } else {
            Text::NoTrayHelp
        }))
    };
    let file = state.clone();
    page(
        Text::AppearanceTitle,
        Text::PreferencesHelp,
        IconName::Palette,
    )
    .title_suffix(move |_, cx| {
        let path = file.read(cx).config_path().map(PathBuf::from);
        h_flex().children(path.map(|path| {
            Button::new("show-config")
                .small()
                .ghost()
                .icon(Icon::new(IconName::FileCog))
                .tooltip(t(Text::PreferencesFile))
                .on_click(move |_, _, cx| cx.reveal_path(&path))
        }))
    })
    .group(SettingGroup::new().items(on_page(Text::AppearanceTitle, [theme, language, font_size])))
    .group(
        SettingGroup::new()
            .title(t(Text::WindowTitle))
            .items(on_page(Text::AppearanceTitle, [close_to_tray])),
    )
}

fn view_label(view: MailView) -> Text {
    match view {
        MailView::Web => Text::MailViewWeb,
        MailView::Native => Text::MailViewNative,
    }
}

fn reading(state: &Entity<AppState>) -> SettingPage {
    const VIEWS: &[MailView] = &[MailView::Web, MailView::Native];
    let conversations = {
        let (read, write) = (state.clone(), state.clone());
        SettingItem::new(
            t(Text::GroupConversations),
            SettingField::switch(
                move |cx| read.read(cx).by_conversation,
                move |on, cx| {
                    write.update(cx, |state, cx| {
                        if state.by_conversation != on {
                            state.toggle_conversations(cx);
                        }
                    });
                },
            ),
        )
    };
    let view = {
        let (read, write) = (state.clone(), state.clone());
        choice(
            Text::MailViewTitle,
            VIEWS,
            view_label,
            move |cx| read.read(cx).config().general.mail_view,
            move |view, cx| write.update(cx, |state, cx| state.set_mail_view(view, cx)),
        )
        .description(t(Text::FromNextStart))
    };
    let pictures = {
        let (read, write) = (state.clone(), state.clone());
        choice(
            Text::RemotePicturesTitle,
            &REMOTE_PICTURES,
            remote_label,
            move |cx| read.read(cx).config().images.remote,
            move |policy, cx| write.update(cx, |state, cx| state.set_remote_pictures(policy, cx)),
        )
    };
    let trusted = {
        let state = state.clone();
        SettingItem::new(
            t(Text::TrustedTitle),
            SettingField::render(move |_, window, cx| {
                let written = state.clone();
                let field = TextField {
                    id: "trusted-senders".into(),
                    title: t(Text::TrustedTitle).into(),
                    value: state.read(cx).config().images.trusted_senders.join("\n"),
                    placeholder: "@example.com".into(),
                    problem: SharedString::default(),
                    disabled: false,
                    accept: Rc::new(move |text, cx| {
                        let senders = fields::entries(text);
                        let known = senders.join("\n");
                        written.update(cx, |state, cx| state.set_trusted_senders(senders, cx));
                        Some(known)
                    }),
                };
                fields::area(field, window, cx)
            }),
        )
        .description(format!(
            "{}. {}",
            t(Text::TrustedHelp),
            t(Text::RemotePicturesAskHelp)
        ))
        .layout(Axis::Vertical)
    };
    page(
        Text::ReadingTitle,
        Text::PreferencesHelp,
        IconName::BookOpen,
    )
    .group(
        SettingGroup::new()
            .title(t(Text::ListTitle))
            .items(on_page(Text::ReadingTitle, [conversations])),
    )
    .group(
        SettingGroup::new()
            .title(t(Text::Messages))
            .items(on_page(Text::ReadingTitle, [view])),
    )
    .group(
        SettingGroup::new()
            .title(t(Text::RemotePicturesTitle))
            .description(t(Text::RemotePicturesHelp))
            .items(on_page(Text::ReadingTitle, [pictures, trusted])),
    )
}

fn write_label(write: Write) -> Text {
    match write {
        Write::Marks => Text::WriteMarks,
        Write::Moves => Text::WriteMoves,
        Write::Drafts => Text::WriteDrafts,
        Write::Send => Text::WriteSend,
        Write::Attachments => Text::WriteAttachments,
        Write::Settings => Text::WriteSettings,
        Write::Replies => Text::WriteReplies,
    }
}

fn permissions(state: &Entity<AppState>, cx: &App) -> SettingPage {
    let app = state.read(cx);
    let items = Write::ALL.map(|write| {
        let (read, written) = (state.clone(), state.clone());
        let item = SettingItem::new(
            t(write_label(write)),
            SettingField::switch(
                move |cx| read.read(cx).config().mailbox.allows(write),
                move |on, cx| written.update(cx, |state, cx| state.allow_write(write, on, cx)),
            ),
        );
        // The switch may say yes while the app still says no: tell why.
        let waiting = app.config().mailbox.allows(write) && !app.may(write.kind());
        if waiting && !owa_source::PROVEN.allows(write.kind()) {
            item.description(t(Text::WritesUntried))
        } else if waiting {
            item.description(t(Text::FromNextStart))
        } else {
            item
        }
    });
    page(Text::WritesTitle, Text::WritesHelp, IconName::ShieldCheck)
        .group(SettingGroup::new().items(on_page(Text::WritesTitle, items)))
}

fn synchronization(state: &Entity<AppState>) -> SettingPage {
    let counter = |title: Text,
                   range: std::ops::RangeInclusive<u32>,
                   step: u32,
                   read: fn(&config::Sync) -> f64,
                   write: fn(&mut config::Sync, f64)| {
        let (reader, writer) = (state.clone(), state.clone());
        number(
            title,
            range,
            step,
            move |cx| read(&reader.read(cx).config().sync),
            move |value, cx| {
                writer.update(cx, |state, cx| {
                    let mut sync = state.config().sync.clone();
                    write(&mut sync, value);
                    state.set_sync(sync, cx);
                });
            },
        )
    };
    page(Text::SyncTitle, Text::PreferencesHelp, IconName::RefreshCw)
        .group(SettingGroup::new().items(on_page(
            Text::SyncTitle,
            [
                counter(
                    Text::PollFocused,
                    5..=3600,
                    5,
                    |sync| sync.poll_focused_seconds as f64,
                    |sync, value| sync.poll_focused_seconds = value as u64,
                ),
                counter(
                    Text::PollBackground,
                    5..=86_400,
                    30,
                    |sync| sync.poll_background_seconds as f64,
                    |sync, value| sync.poll_background_seconds = value as u64,
                ),
            ],
        )))
        .group(
            SettingGroup::new().items(on_page(
                Text::SyncTitle,
                [
                    counter(
                        Text::FirstInbox,
                        10..=5000,
                        50,
                        |sync| sync.initial_inbox_messages as f64,
                        |sync, value| sync.initial_inbox_messages = value as usize,
                    )
                    .description(t(Text::FromNextStart)),
                    counter(
                        Text::FirstFolders,
                        0..=5000,
                        50,
                        |sync| sync.initial_folder_messages as f64,
                        |sync, value| sync.initial_folder_messages = value as usize,
                    )
                    .description(t(Text::FromNextStart)),
                    counter(
                        Text::KeepBodies,
                        0..=600,
                        1,
                        |sync| f64::from(sync.body_retention_months),
                        |sync, value| sync.body_retention_months = value as u32,
                    )
                    .description(format!(
                        "{} {}",
                        t(Text::KeepBodiesHelp),
                        t(Text::FromNextStart)
                    )),
                ],
            )),
        )
}

fn engine_label(kind: EngineKind) -> Text {
    match kind {
        EngineKind::Auto => Text::BrowserAuto,
        EngineKind::Chromium => Text::BrowserChromium,
    }
}

fn connection(state: &Entity<AppState>) -> SettingPage {
    const KINDS: &[EngineKind] = &[EngineKind::Auto, EngineKind::Chromium];
    let kind = {
        let (read, write) = (state.clone(), state.clone());
        choice(
            Text::BrowserKind,
            KINDS,
            engine_label,
            move |cx| read.read(cx).config().engine.kind,
            move |kind, cx| {
                write.update(cx, |state, cx| {
                    let path = state.config().engine.browser_path.clone();
                    state.set_engine(kind, path, cx);
                });
            },
        )
        .description(t(Text::FromNextStart))
    };
    let path = {
        let state = state.clone();
        SettingItem::new(
            t(Text::BrowserPath),
            SettingField::render(move |_, window, cx| {
                let written = state.clone();
                let current = state.read(cx).config().engine.browser_path.clone();
                let field = TextField {
                    id: "browser-path".into(),
                    title: t(Text::BrowserPath).into(),
                    value: current
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                    placeholder: SharedString::default(),
                    problem: t(Text::BrowserPathWrong).into(),
                    disabled: false,
                    accept: Rc::new(move |text, cx| {
                        let text = text.trim();
                        let path = (!text.is_empty()).then(|| PathBuf::from(text));
                        if path.as_ref().is_some_and(|path| !path.is_file()) {
                            return None;
                        }
                        written.update(cx, |state, cx| {
                            let kind = state.config().engine.kind;
                            state.set_engine(kind, path, cx);
                        });
                        Some(text.to_owned())
                    }),
                };
                fields::line(field, window, cx)
            }),
        )
        .description(format!(
            "{}. {}",
            t(Text::BrowserPathHelp),
            t(Text::FromNextStart)
        ))
    };
    page(Text::BrowserTitle, Text::BrowserHelp, IconName::Globe)
        .group(SettingGroup::new().items(on_page(Text::BrowserTitle, [kind, path])))
}

fn keys(state: &Entity<AppState>) -> SettingPage {
    let mac = cfg!(target_os = "macos");
    let items = keymap::COMMANDS.iter().map(|command| {
        let state = state.clone();
        let usual: Vec<String> = command
            .keys
            .iter()
            .map(|keys| keymap::display_keys(&keymap::platform_keys(keys, mac), mac))
            .collect();
        let usual = SharedString::from(usual.join(", "));
        SettingItem::new(
            t(command.title),
            SettingField::render(move |_, window, cx| {
                let written = state.clone();
                let field = TextField {
                    id: SharedString::from(format!("key-{}", command.id)),
                    title: t(command.title).into(),
                    value: state
                        .read(cx)
                        .config()
                        .keys
                        .get(command.id)
                        .cloned()
                        .unwrap_or_default(),
                    placeholder: usual.clone(),
                    problem: t(Text::KeysWrong).into(),
                    disabled: false,
                    accept: Rc::new(move |text, cx| {
                        let keys = text.trim();
                        let keys = (!keys.is_empty()).then(|| keys.to_owned());
                        if let Some(keys) = &keys
                            && !keymap::valid_keys(&keymap::platform_keys(keys, mac))
                        {
                            return None;
                        }
                        let known = keys.clone().unwrap_or_default();
                        written.update(cx, |state, cx| state.set_keys(command.id, keys, cx));
                        Some(known)
                    }),
                };
                fields::line(field, window, cx)
            }),
        )
        .keywords([command.id])
    });
    page(Text::KeysTitle, Text::KeysHelp, IconName::Keyboard)
        .description(format!("{} {}", t(Text::KeysHelp), t(Text::FromNextStart)))
        .group(SettingGroup::new().items(on_page(Text::KeysTitle, items)))
}

fn updates(state: &Entity<AppState>, cx: &App) -> SettingPage {
    let Some(updates) = state.read(cx).updates().cloned() else {
        return page(Text::UpdatesTitle, Text::UpdatesNotHere, IconName::Download).group(
            SettingGroup::new().items(on_page(
                Text::UpdatesTitle,
                [SettingItem::render(|_, _, cx| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "{} {}",
                            t(Text::UpdateRunning),
                            env!("CARGO_PKG_VERSION")
                        ))
                })],
            )),
        );
    };
    let channel = {
        let (read, write) = (state.clone(), state.clone());
        choice(
            Text::ChannelTitle,
            &CHANNELS,
            channel_label,
            move |cx| read.read(cx).config().updates.channel,
            move |channel, cx| write.update(cx, |state, cx| state.set_update_channel(channel, cx)),
        )
        .description(t(Text::ChannelHelp))
        .layout(Axis::Vertical)
    };
    let automatic = {
        let (read, write) = (state.clone(), state.clone());
        SettingItem::new(
            t(Text::UpdateCheckAutomatically),
            SettingField::switch(
                move |cx| read.read(cx).config().updates.check,
                move |check, cx| write.update(cx, |state, cx| state.set_update_check(check, cx)),
            ),
        )
    };
    page(Text::UpdatesTitle, Text::UpdatesHelp, IconName::Download).group(
        SettingGroup::new().items(on_page(
            Text::UpdatesTitle,
            [channel, automatic, installed(updates, cx)],
        )),
    )
}

/// The version that runs, what is known of a newer one, and the button that asks.
fn installed(updates: Entity<Updates>, cx: &App) -> SettingItem {
    let current = updates.read(cx);
    let status = super::update_status(current.status());
    let item = SettingItem::new(
        format!("{} {}", t(Text::UpdateRunning), current.running()),
        SettingField::render({
            let updates = updates.clone();
            move |_, _, _| {
                let updates = updates.clone();
                Button::new("settings-update-now")
                    .small()
                    .min_w(px(120.))
                    .label(t(Text::UpdateCheckNow))
                    .on_click(move |_, _, cx| updates.update(cx, |updates, cx| updates.check(cx)))
            }
        }),
    );
    if status.is_empty() {
        item
    } else {
        item.description(status)
    }
}

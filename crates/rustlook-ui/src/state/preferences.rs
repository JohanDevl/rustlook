//! The settings of Rustlook itself: each change is written to `config.toml` and applied at
//! once, except those the documentation of [`rustlook_core::config`] ties to the start of
//! the app.

use std::path::{Path, PathBuf};

use gpui_kit::Context;
use rustlook_core::config::{self, RemotePictures, UpdateChannel, Write};

use super::AppState;

impl AppState {
    /// Writes the settings to their file, when the app has one.
    pub(super) fn save_config(&self) {
        if let Some(path) = &self.config_path
            && let Err(error) = self.config.save(path)
        {
            // The change holds until the app closes all the same.
            tracing::warn!(%error, "the settings could not be saved");
        }
    }

    /// Takes over the settings the user changed from another mailbox: `config.toml` is one
    /// for all. The file has them already.
    pub(crate) fn adopt_config(&mut self, config: &config::Config, cx: &mut Context<Self>) {
        if self.config == *config {
            return;
        }
        let before = std::mem::replace(&mut self.config, config.clone());
        if before.mailbox != self.config.mailbox {
            self.apply_writes();
        }
        self.share_rights();
        if before.sync != self.config.sync && self.poll_task.is_some() {
            self.start_polling(cx);
        }
        if before.general.conversations != self.config.general.conversations {
            self.by_conversation = self.config.general.conversations;
            self.reload_messages(cx);
        }
        self.redraw_body(cx);
        cx.notify();
    }

    /// Which messages load their pictures from the web without asking. The open message is
    /// drawn again at once.
    pub fn set_remote_pictures(&mut self, policy: RemotePictures, cx: &mut Context<Self>) {
        if self.config.images.remote == policy {
            return;
        }
        self.config.images.remote = policy;
        self.save_config();
        self.redraw_body(cx);
        cx.notify();
    }

    /// The theme the settings ask for. The window applies it.
    pub fn set_theme(&mut self, theme: config::Theme, cx: &mut Context<Self>) {
        if self.config.general.theme != theme {
            self.config.general.theme = theme;
            self.save_config();
            cx.notify();
        }
    }

    /// Whether closing the window leaves Rustlook running.
    pub fn set_close_to_tray(&mut self, stay: bool, cx: &mut Context<Self>) {
        self.change_config(|config| config.general.close_to_tray = stay, cx);
    }

    /// What tells of new mail outside the window.
    pub fn set_notifications(
        &mut self,
        notifications: config::Notifications,
        cx: &mut Context<Self>,
    ) {
        self.change_config(|config| config.notifications = notifications, cx);
    }

    /// Which builds are offered as updates.
    pub fn set_update_channel(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        self.config.updates.channel = channel;
        self.save_config();
        if let Some(updates) = &self.updates {
            updates.update(cx, |updates, cx| updates.set_channel(channel, cx));
        }
        cx.notify();
    }

    /// Whether Rustlook looks for updates by itself.
    pub fn set_update_check(&mut self, check: bool, cx: &mut Context<Self>) {
        self.config.updates.check = check;
        self.save_config();
        if let Some(updates) = &self.updates {
            updates.update(cx, |updates, _| updates.set_automatic(check));
        }
        cx.notify();
    }

    /// The file the settings are kept in, when the app has one.
    pub fn config_path(&self) -> Option<&Path> {
        self.config_path.as_deref()
    }

    /// Changes something in `config.toml` that nothing in the window follows at once.
    pub(super) fn change_config(
        &mut self,
        change: impl FnOnce(&mut config::Config),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.config);
        self.save_config();
        cx.notify();
    }

    /// How the calendar shows the mailboxes.
    pub fn change_calendar(
        &mut self,
        change: impl FnOnce(&mut config::Calendar),
        cx: &mut Context<Self>,
    ) {
        self.change_config(|config| change(&mut config.calendar), cx);
    }

    /// The language the settings ask for. The window applies it.
    pub fn set_language(&mut self, language: config::Language, cx: &mut Context<Self>) {
        self.change_config(|config| config.general.language = language, cx);
    }

    /// The size of the text. The window applies it, except to the open message.
    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.change_config(|config| config.general.font_size = size.clamp(9., 32.), cx);
        self.redraw_body(cx);
    }

    /// What draws the messages, from the next start.
    pub fn set_mail_view(&mut self, view: config::MailView, cx: &mut Context<Self>) {
        self.change_config(|config| config.general.mail_view = view, cx);
    }

    /// The senders whose pictures always show.
    pub fn set_trusted_senders(&mut self, senders: Vec<String>, cx: &mut Context<Self>) {
        self.change_config(|config| config.images.trusted_senders = senders, cx);
        self.redraw_body(cx);
    }

    /// Which browser holds the session, from the next start.
    pub fn set_engine(
        &mut self,
        kind: config::EngineKind,
        browser: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.change_config(
            |config| {
                config.engine.kind = kind;
                config.engine.browser_path = browser;
            },
            cx,
        );
    }

    /// Drops the text of the messages older than the settings keep, once per run.
    pub(super) fn drop_old_bodies(&mut self) {
        if std::mem::replace(&mut self.old_bodies_dropped, true) {
            return;
        }
        let now = jiff::Timestamp::now().as_millisecond();
        if let Err(error) = self.engine.purge_old_bodies(&self.config.sync, now) {
            tracing::warn!(%error, "the old messages could not be dropped from the cache");
        }
    }

    /// How often new mail is looked for and how much is kept. The intervals apply now, the
    /// rest from the next start.
    pub fn set_sync(&mut self, sync: config::Sync, cx: &mut Context<Self>) {
        let focused = sync.poll_focused_seconds.max(5);
        let sync = config::Sync {
            poll_focused_seconds: focused,
            poll_background_seconds: sync.poll_background_seconds.max(focused),
            ..sync
        };
        self.change_config(|config| config.sync = sync, cx);
        if self.poll_task.is_some() {
            self.start_polling(cx);
        }
    }

    /// Whether Rustlook may make this kind of change in the mailbox. Taking the right away
    /// applies at once. Giving it does too when the app started with it, and waits for the
    /// next start otherwise.
    pub fn allow_write(&mut self, write: Write, allowed: bool, cx: &mut Context<Self>) {
        self.change_config(|config| config.mailbox.allow(write, allowed), cx);
        self.apply_writes();
        self.share_rights();
        cx.notify();
    }

    fn apply_writes(&mut self) {
        let writes = self.config.mailbox.permissions().and(self.granted);
        self.engine = self.engine.clone().allowing(writes);
    }

    /// The keys of a command, from the next start. `None` goes back to its own.
    pub fn set_keys(&mut self, command: &str, keys: Option<String>, cx: &mut Context<Self>) {
        self.change_config(
            |config| {
                match keys {
                    Some(keys) => config.keys.insert(command.to_owned(), keys),
                    None => config.keys.remove(command),
                };
            },
            cx,
        );
    }
}

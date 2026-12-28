//! The user's settings: `config.toml` in the standard configuration folder of the OS.
//!
//! Every key is optional. A missing file or a missing key means the default, and keys this
//! build does not know are ignored, so a file written for a newer version still loads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::FIRST_MAILBOX;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("cannot write {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
    #[error("{path} is not valid: {message}")]
    Invalid { path: String, message: String },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follows the OS setting.
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// The language of the OS when it is French, English otherwise.
    #[default]
    Auto,
    En,
    Fr,
}

/// How the body of a message is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailView {
    /// By the web view of the OS where there is one (macOS, Windows): the message looks as
    /// its sender made it. Native elsewhere.
    #[default]
    Web,
    /// With Rustlook's own widgets: text, lists, quotes and simple tables, no colours or
    /// layout of the sender.
    Native,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub theme: Theme,
    pub language: Language,
    /// The base size of the text, in pixels.
    pub font_size: f32,
    /// Whether the message list shows one line per conversation instead of one per message.
    pub conversations: bool,
    pub mail_view: MailView,
    /// Whether closing the window leaves Rustlook running, where the desktop shows an icon
    /// that brings the window back. Closing quits otherwise.
    pub close_to_tray: bool,
}

impl Default for General {
    fn default() -> Self {
        General {
            theme: Theme::default(),
            language: Language::default(),
            font_size: 14.0,
            conversations: false,
            mail_view: MailView::default(),
            close_to_tray: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    /// WebView2 on Windows, an installed Chromium browser on Linux and macOS.
    #[default]
    Auto,
    /// An installed Chromium browser on Windows too (Edge is always there). Unlike WebView2
    /// it keeps a sign-in that lives in session cookies from one start to the next.
    Chromium,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Engine {
    pub kind: EngineKind,
    /// The Chromium browser to use, instead of the first one found among Chrome, Edge,
    /// Chromium and Brave. Not used by WebView2.
    pub browser_path: Option<PathBuf>,
}

/// A kind of change Rustlook may make in the mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Write {
    /// Read and unread marks, follow-up flags.
    Marks,
    /// Moving, archiving and deleting (to the deleted items).
    Moves,
    /// Saving drafts in the Drafts folder.
    Drafts,
    /// Sending mail, after a confirmation each time.
    Send,
    /// Sending files with a message.
    Attachments,
    /// Changing the settings of the mailbox, except its automatic replies.
    Settings,
    /// Changing the automatic replies.
    Replies,
    /// Answering invitations to meetings, after a confirmation each time.
    Meetings,
}

impl Write {
    pub const ALL: [Write; 8] = [
        Write::Marks,
        Write::Moves,
        Write::Drafts,
        Write::Send,
        Write::Attachments,
        Write::Settings,
        Write::Replies,
        Write::Meetings,
    ];

    /// What the engine calls this kind of change.
    pub fn kind(self) -> crate::source::WriteKind {
        use crate::source::WriteKind;
        match self {
            Write::Marks => WriteKind::Marks,
            Write::Moves => WriteKind::Moves,
            Write::Drafts => WriteKind::Drafts,
            Write::Send => WriteKind::Send,
            Write::Attachments => WriteKind::Attachments,
            Write::Settings => WriteKind::Settings,
            Write::Replies => WriteKind::Replies,
            Write::Meetings => WriteKind::Meetings,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mailbox {
    /// What Rustlook may change in the mailbox. Not set, the default: everything a mail
    /// client does. `writes = []` makes Rustlook only read the mailbox, and a shorter list
    /// keeps it to those kinds of changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writes: Option<Vec<Write>>,
}

impl Mailbox {
    /// The permissions these settings give.
    pub fn permissions(&self) -> crate::source::Writes {
        use crate::source::Writes;
        let Some(writes) = &self.writes else {
            return Writes::ALL;
        };
        writes
            .iter()
            .fold(Writes::NONE, |allowed, write| allowed.with(write.kind()))
    }

    /// Whether these settings allow `write`.
    pub fn allows(&self, write: Write) -> bool {
        self.writes
            .as_ref()
            .is_none_or(|writes| writes.contains(&write))
    }

    /// Allows `write`, or not. Everything allowed is written as the default is: not at all,
    /// so that kinds of changes a later version learns are allowed too.
    pub fn allow(&mut self, write: Write, allowed: bool) {
        let writes: Vec<Write> = Write::ALL
            .into_iter()
            .filter(|kind| match *kind == write {
                true => allowed,
                false => self.allows(*kind),
            })
            .collect();
        self.writes = (writes.len() < Write::ALL.len()).then_some(writes);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sync {
    /// Seconds between two checks for new mail while the window has the focus.
    pub poll_focused_seconds: u64,
    /// Seconds between two checks while the window is in the background.
    pub poll_background_seconds: u64,
    /// How many of the latest messages of the inbox the first sync fetches.
    pub initial_inbox_messages: usize,
    /// How many of the latest messages of every other folder the first sync fetches.
    pub initial_folder_messages: usize,
    /// Message bodies older than this many months are dropped from the cache (the headers
    /// stay). `0` keeps them forever.
    pub body_retention_months: u32,
}

impl Default for Sync {
    fn default() -> Self {
        Sync {
            poll_focused_seconds: 30,
            poll_background_seconds: 300,
            initial_inbox_messages: 200,
            initial_folder_messages: 50,
            body_retention_months: 12,
        }
    }
}

/// What tells of new mail outside the window. Only the inbox of each mailbox counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    /// A system notification for each new message.
    pub enabled: bool,
    /// Neither notifications nor sound for now. The unread count still shows.
    pub do_not_disturb: bool,
    /// A sound with the notifications. Off by default: the OS silences the notifications by
    /// itself when the user asked it for quiet, but it does not silence this sound.
    pub sound: bool,
    /// How many messages are unread, on the icon of Rustlook.
    pub badge: bool,
}

impl Notifications {
    /// Whether new mail is announced now.
    pub fn announces(&self) -> bool {
        self.enabled && !self.do_not_disturb
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            enabled: true,
            do_not_disturb: false,
            sound: false,
            badge: true,
        }
    }
}

/// How many days the calendar shows at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarView {
    Day,
    /// The days the user works, as the settings of the mailbox say.
    #[default]
    WorkWeek,
    Week,
}

/// The calendar, which shows every mailbox together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Calendar {
    pub view: CalendarView,
    /// The mailboxes whose events are left out, by number: 1 is the first one, and the others
    /// have the name of their folder.
    pub hidden_mailboxes: Vec<u32>,
}

impl Calendar {
    /// Shows the events of a mailbox, or leaves them out.
    pub fn show_mailbox(&mut self, mailbox: u32, shown: bool) {
        self.hidden_mailboxes.retain(|number| *number != mailbox);
        if !shown {
            self.hidden_mailboxes.push(mailbox);
            self.hidden_mailboxes.sort_unstable();
        }
    }
}

/// Which messages load their pictures from the web without asking. Loading one tells its
/// server that the mail was opened, and from where. Pictures the message carries itself
/// always show, and mail in the junk folder never loads any without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemotePictures {
    /// Every message, as Outlook does.
    Always,
    /// Mail from colleagues (mailboxes of the organization's own directory, as the server
    /// says): their signatures, for instance. Others wait to be asked.
    #[default]
    Organization,
    /// None until asked, except from trusted senders.
    Ask,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Images {
    /// Senders whose remote pictures load without asking: full addresses, or `@domain` for
    /// everybody at a domain.
    pub trusted_senders: Vec<String>,
    pub remote: RemotePictures,
}

/// The local MCP server: what the AI agents of this computer may do with the mailboxes. Each
/// kind of change has a permission of its own, off unless the user turns it on, and none goes
/// beyond what `[mailbox]` lets Rustlook itself do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mcp {
    /// Whether the server runs. Off unless the user turns it on.
    pub enabled: bool,
    /// The port of 127.0.0.1 it listens on.
    pub port: u16,
    /// Whether agents may reach every mailbox, those added later included.
    pub all_mailboxes: bool,
    /// The mailboxes agents may reach otherwise, by number: 1 is the first one, and the others
    /// have the name of their folder. Only the first one unless the user adds others.
    pub mailboxes: Vec<u32>,
    /// Whether agents may read every folder of those mailboxes, those made later included.
    pub all_folders: bool,
    /// The folders agents may read otherwise, by the id the server gives them.
    pub folders: Vec<String>,
    /// Whether agents may save drafts in the Drafts folder.
    pub drafts: bool,
    /// Whether agents may send the drafts they saved, without the user confirming.
    pub send: bool,
    /// Whether agents may move messages between the folders they may read.
    pub moves: bool,
    /// Whether agents may move messages to the deleted items.
    pub deletes: bool,
}

impl Mcp {
    pub const DEFAULT_PORT: u16 = 40725;

    /// Whether agents may reach the mailbox with this number.
    pub fn may_reach(&self, mailbox: u32) -> bool {
        self.enabled && (self.all_mailboxes || self.mailboxes.contains(&mailbox))
    }

    /// Lets agents reach a mailbox, or not.
    pub fn allow_mailbox(&mut self, mailbox: u32, allowed: bool) {
        self.mailboxes.retain(|number| *number != mailbox);
        if allowed {
            self.mailboxes.push(mailbox);
            self.mailboxes.sort_unstable();
        }
    }

    /// Whether agents may read the folder with this server id, in a mailbox they may reach.
    pub fn may_read(&self, folder: &str) -> bool {
        self.enabled && (self.all_folders || self.folders.iter().any(|id| id == folder))
    }

    /// Lets agents read a folder, or not.
    pub fn allow_folder(&mut self, folder: &str, allowed: bool) {
        self.folders.retain(|id| id != folder);
        if allowed {
            self.folders.push(folder.to_owned());
        }
    }
}

impl Default for Mcp {
    fn default() -> Self {
        Mcp {
            enabled: false,
            port: Mcp::DEFAULT_PORT,
            all_mailboxes: false,
            mailboxes: vec![FIRST_MAILBOX],
            all_folders: false,
            folders: Vec::new(),
            drafts: false,
            send: false,
            moves: false,
            deletes: false,
        }
    }
}

/// Which builds are offered as updates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    /// The releases.
    #[default]
    Stable,
    /// The pre-releases, built from each change of the development branch.
    Nightly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    pub channel: UpdateChannel,
    /// Whether Rustlook looks for a newer build by itself. It never installs one by itself.
    pub check: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            channel: UpdateChannel::default(),
            check: true,
        }
    }
}

/// Everything in `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub engine: Engine,
    pub mailbox: Mailbox,
    pub sync: Sync,
    pub notifications: Notifications,
    pub calendar: Calendar,
    pub images: Images,
    pub updates: Updates,
    pub mcp: Mcp,
    /// Keyboard shortcuts that differ from the defaults: action name to keystroke, e.g.
    /// `archive = "e"`. The UI knows the actions and their defaults.
    pub keys: BTreeMap<String, String>,
}

impl Config {
    /// Parses the content of a `config.toml`.
    pub fn parse(text: &str) -> Result<Config, String> {
        toml::from_str::<Config>(text)
            .map(Config::sanitized)
            .map_err(|error| error.to_string())
    }

    /// Values a typo could make harmful are brought back into range.
    fn sanitized(mut self) -> Config {
        self.general.font_size = self.general.font_size.clamp(9.0, 32.0);
        self.sync.poll_focused_seconds = self.sync.poll_focused_seconds.max(5);
        self.sync.poll_background_seconds = self
            .sync
            .poll_background_seconds
            .max(self.sync.poll_focused_seconds);
        if self.mcp.port == 0 {
            self.mcp.port = Mcp::DEFAULT_PORT;
        }
        self.sync.initial_inbox_messages = self.sync.initial_inbox_messages.clamp(10, 5000);
        self.sync.initial_folder_messages = self.sync.initial_folder_messages.clamp(0, 5000);
        self
    }

    /// The settings in `path`. A missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Config::default());
            }
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.display().to_string(),
                    source,
                });
            }
        };
        Config::parse(&text).map_err(|message| ConfigError::Invalid {
            path: path.display().to_string(),
            message,
        })
    }

    /// Like [`Config::load`], but a broken file gives the defaults and the error to show,
    /// so that a typo never keeps the app from starting.
    pub fn load_or_default(path: &Path) -> (Config, Option<ConfigError>) {
        match Config::load(path) {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(error)),
        }
    }

    /// Writes the settings to `path`, creating its folder. Comments in the file are lost.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let failed = |source| ConfigError::Write {
            path: path.display().to_string(),
            source,
        };
        let text = toml::to_string_pretty(self)
            .map_err(|error| failed(std::io::Error::other(error.to_string())))?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        std::fs::write(path, text).map_err(failed)
    }

    /// Whether remote pictures of mail from `address` load without asking.
    pub fn is_trusted_sender(&self, address: &str) -> bool {
        let address = address.trim().to_lowercase();
        if address.is_empty() {
            return false;
        }
        self.images.trusted_senders.iter().any(|trusted| {
            let trusted = trusted.trim().to_lowercase();
            match trusted.strip_prefix('@') {
                Some(domain) => !domain.is_empty() && address.ends_with(&format!("@{domain}")),
                None => !trusted.is_empty() && address == trusted,
            }
        })
    }

    /// Adds `address` to the trusted senders. Returns whether the list changed.
    pub fn trust_sender(&mut self, address: &str) -> bool {
        let address = address.trim().to_lowercase();
        if address.is_empty() || self.is_trusted_sender(&address) {
            return false;
        }
        self.images.trusted_senders.push(address);
        true
    }

    /// The cutoff before which cached bodies are dropped, given the time now in Unix
    /// milliseconds. `None` when bodies are kept forever.
    pub fn body_retention_cutoff(&self, now: i64) -> Option<i64> {
        const MONTH: i64 = 30 * 86_400_000;
        (self.sync.body_retention_months > 0)
            .then(|| now - i64::from(self.sync.body_retention_months) * MONTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.general.theme, Theme::System);
        assert_eq!(config.general.language, Language::Auto);
        assert!(config.general.close_to_tray);
        assert!(config.notifications.announces() && !config.notifications.sound);
        assert!(
            !config.mcp.enabled,
            "the MCP server is off unless asked for"
        );
        assert_eq!(config.engine.kind, EngineKind::Auto);
        assert_eq!(config.engine.browser_path, None);
    }

    #[test]
    fn every_section_can_be_set() {
        let config = Config::parse(
            r#"
            [general]
            theme = "light"
            language = "fr"
            font_size = 16
            close_to_tray = false

            [engine]
            kind = "chromium"
            browser_path = "/opt/chromium/chrome"

            [sync]
            poll_focused_seconds = 15
            poll_background_seconds = 600
            initial_inbox_messages = 500
            body_retention_months = 0

            [notifications]
            enabled = false
            do_not_disturb = true
            sound = true
            badge = false

            [images]
            trusted_senders = ["news@example.com", "@example.org"]

            [mcp]
            enabled = true
            port = 0
            folders = ["inbox-id"]
            drafts = true

            [keys]
            archive = "y"
            delete = "d"
            "#,
        )
        .unwrap();
        assert_eq!(config.general.theme, Theme::Light);
        assert_eq!(config.general.language, Language::Fr);
        assert_eq!(config.general.font_size, 16.0);
        assert!(!config.general.close_to_tray);
        assert_eq!(config.engine.kind, EngineKind::Chromium);
        assert_eq!(
            config.engine.browser_path.as_deref(),
            Some(Path::new("/opt/chromium/chrome"))
        );
        assert_eq!(config.sync.poll_focused_seconds, 15);
        assert_eq!(config.sync.initial_inbox_messages, 500);
        assert_eq!(
            config.sync.initial_folder_messages, 50,
            "an unset key keeps its default"
        );
        assert_eq!(
            config.notifications,
            Notifications {
                enabled: false,
                do_not_disturb: true,
                sound: true,
                badge: false,
            }
        );
        assert_eq!(
            config.mcp,
            Mcp {
                enabled: true,
                port: Mcp::DEFAULT_PORT,
                all_mailboxes: false,
                mailboxes: vec![FIRST_MAILBOX],
                all_folders: false,
                folders: vec!["inbox-id".into()],
                drafts: true,
                send: false,
                moves: false,
                deletes: false,
            },
            "what is not written is not allowed, and an impossible port is replaced"
        );
        assert!(config.mcp.may_read("inbox-id") && !config.mcp.may_read("other-id"));
        assert!(config.mcp.may_reach(FIRST_MAILBOX) && !config.mcp.may_reach(2));
        assert_eq!(
            config.images.remote,
            RemotePictures::Organization,
            "safe by default: only colleagues' pictures load without asking"
        );
        for (written, policy) in [
            ("always", RemotePictures::Always),
            ("organization", RemotePictures::Organization),
            ("ask", RemotePictures::Ask),
        ] {
            let config = Config::parse(&format!("[images]\nremote = \"{written}\"")).unwrap();
            assert_eq!(config.images.remote, policy);
        }
        assert!(Config::parse("[images]\nremote = \"sometimes\"").is_err());
        assert_eq!(config.keys["archive"], "y");
        assert_eq!(config.body_retention_cutoff(1_000_000), None);
    }

    #[test]
    fn the_calendar_remembers_its_view_and_the_mailboxes_left_out() {
        let mut config = Config::default();
        assert_eq!(config.calendar.view, CalendarView::WorkWeek);
        config.calendar.view = CalendarView::Day;
        config.calendar.show_mailbox(3, false);
        config.calendar.show_mailbox(2, false);
        config.calendar.show_mailbox(2, false);
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("view = \"day\""), "{text}");
        let mut read = Config::parse(&text).unwrap();
        assert_eq!(read.calendar.hidden_mailboxes, [2, 3]);
        read.calendar.show_mailbox(3, true);
        assert_eq!(read.calendar.hidden_mailboxes, [2]);
    }

    #[test]
    fn unknown_keys_are_ignored_and_bad_values_are_errors() {
        let config =
            Config::parse("future_option = 1\n[general]\nshiny = true\ntheme = \"dark\"").unwrap();
        assert_eq!(config.general.theme, Theme::Dark);
        assert!(Config::parse("[general]\ntheme = \"purple\"").is_err());
        assert!(Config::parse("[general\ntheme = ").is_err());
    }

    #[test]
    fn the_settings_can_limit_what_is_changed_in_the_mailbox() {
        use crate::source::Writes;
        assert_eq!(Config::default().mailbox.permissions(), Writes::ALL);
        let read_only = Config::parse("[mailbox]\nwrites = []").unwrap();
        assert_eq!(read_only.mailbox.permissions(), Writes::NONE);
        let config = Config::parse("[mailbox]\nwrites = [\"marks\", \"drafts\"]").unwrap();
        assert_eq!(
            config.mailbox.permissions(),
            Writes {
                marks: true,
                drafts: true,
                ..Writes::NONE
            }
        );
        let all = Config::parse(
            "[mailbox]\nwrites = [\"marks\", \"moves\", \"drafts\", \"send\", \"attachments\", \"settings\", \"replies\", \"meetings\"]",
        );
        assert_eq!(all.unwrap().mailbox.permissions(), Writes::ALL);
        // A word that is not a kind of write is an error, not a silent permission.
        assert!(Config::parse("[mailbox]\nwrites = [\"everything\"]").is_err());
    }

    #[test]
    fn a_kind_of_write_is_taken_away_and_given_back() {
        let mut mailbox = Mailbox::default();
        mailbox.allow(Write::Send, false);
        assert!(!mailbox.allows(Write::Send) && mailbox.allows(Write::Settings));
        assert!(!mailbox.permissions().send && mailbox.permissions().replies);
        mailbox.allow(Write::Send, true);
        assert_eq!(mailbox, Mailbox::default(), "back to the default");
    }

    #[test]
    fn updates_come_from_the_releases_unless_asked_otherwise() {
        let default = Config::default().updates;
        assert_eq!(default.channel, UpdateChannel::Stable);
        assert!(default.check);
        let nightly = Config::parse("[updates]\nchannel = \"nightly\"").unwrap();
        assert_eq!(nightly.updates.channel, UpdateChannel::Nightly);
        assert!(nightly.updates.check, "an unset key keeps its default");
        assert!(
            !Config::parse("[updates]\ncheck = false")
                .unwrap()
                .updates
                .check
        );
        assert!(Config::parse("[updates]\nchannel = \"beta\"").is_err());
    }

    #[test]
    fn out_of_range_values_are_brought_back() {
        let config = Config::parse(
            "[general]\nfont_size = 400\n[sync]\npoll_focused_seconds = 0\npoll_background_seconds = 1\ninitial_inbox_messages = 1",
        )
        .unwrap();
        assert_eq!(config.general.font_size, 32.0);
        assert_eq!(config.sync.poll_focused_seconds, 5);
        assert_eq!(config.sync.poll_background_seconds, 5);
        assert_eq!(config.sync.initial_inbox_messages, 10);
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_a_broken_one_does_not_stop_the_app() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());

        std::fs::write(&path, "[general]\ntheme = 12").unwrap();
        let (config, error) = Config::load_or_default(&path);
        assert_eq!(config, Config::default());
        let error = error.unwrap().to_string();
        assert!(
            error.contains("config.toml") && error.contains("theme"),
            "{error}"
        );
    }

    #[test]
    fn saved_settings_load_back_the_same() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested").join("config.toml");
        let mut config = Config::default();
        config.general.theme = Theme::Dark;
        config.engine.browser_path = Some(PathBuf::from("/usr/bin/chromium"));
        config.keys.insert("archive".into(), "y".into());
        assert!(config.trust_sender("News@Example.com"));
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
    }

    #[test]
    fn trusted_senders_match_addresses_and_whole_domains() {
        let mut config = Config::default();
        config.images.trusted_senders = vec![
            "News@Example.com".into(),
            "@example.org".into(),
            "@".into(),
            " ".into(),
        ];
        assert!(config.is_trusted_sender("news@example.com"));
        assert!(config.is_trusted_sender(" NEWS@EXAMPLE.COM "));
        assert!(config.is_trusted_sender("anyone@example.org"));
        assert!(!config.is_trusted_sender("other@example.com"));
        assert!(!config.is_trusted_sender("anyone@sub.example.org"));
        assert!(!config.is_trusted_sender("anyone@notexample.org"));
        assert!(!config.is_trusted_sender(""));
        assert!(!config.trust_sender("news@example.com"), "already trusted");
        assert!(config.trust_sender("ada@example.net"));
    }

    #[test]
    fn the_retention_cutoff_counts_months_back() {
        let config = Config::default();
        let now = 2_000_000_000_000;
        assert_eq!(
            config.body_retention_cutoff(now),
            Some(now - 12 * 30 * 86_400_000)
        );
    }
}

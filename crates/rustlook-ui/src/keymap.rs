//! The commands of the app and the keys that run them.
//!
//! Rustlook is used from the keyboard first. Every command is a GPUI action; [`COMMANDS`]
//! lists them with their default keys, which the command palette shows and the `[keys]`
//! section of `config.toml` overrides.

use std::collections::BTreeMap;

use gpui_kit::{Action, App, KeyBinding, Keystroke, Menu, MenuItem, OperatingSystem, actions};

use crate::i18n::Text;

actions!(
    rustlook,
    [
        NextMessage,
        PreviousMessage,
        OpenMessage,
        ArchiveMessage,
        DeleteMessage,
        ToggleRead,
        ToggleFlag,
        MoveToFolder,
        Reply,
        ReplyAll,
        Forward,
        ReplyWithAgent,
        Compose,
        Search,
        GoToInbox,
        GoToSent,
        GoToDrafts,
        GoToCalendar,
        CalendarToday,
        CalendarPrevious,
        CalendarNext,
        CalendarDay,
        CalendarWorkWeek,
        CalendarWeek,
        NextMailbox,
        AddMailbox,
        RemoveMailbox,
        CommandPalette,
        Refresh,
        SignIn,
        SendMessage,
        AttachFiles,
        RemoveAttachment,
        DiscardDraft,
        FocusFolders,
        FocusMessages,
        FocusReader,
        ShowImages,
        TrustSender,
        OpenSettings,
        OpenAttachment,
        ToggleConversations,
        OlderInConversation,
        NewerInConversation,
        OpenInOutlook,
        AcceptMeeting,
        TentativeMeeting,
        DeclineMeeting,
        FollowMeeting,
        ProposeTime,
        RemoveMeeting,
        JoinMeeting,
        ToggleTheme,
        ToggleDoNotDisturb,
        UpdateRustlook,
        ScrollDown,
        ScrollUp,
        ScrollPageDown,
        ScrollPageUp,
        ScrollToTop,
        ScrollToBottom,
        Escape,
        Quit,
    ]
);

/// The key context of the main window. Single-letter keys only apply outside text inputs.
pub const CONTEXT: &str = "Rustlook";
/// The key context of the folder pane and of the reading pane.
pub const FOLDERS_CONTEXT: &str = "Folders";
pub const READER_CONTEXT: &str = "Reader";
/// The key context of the calendar.
pub const CALENDAR_CONTEXT: &str = "Calendar";
/// The key context of the pane a message is written in.
pub const COMPOSE_CONTEXT: &str = "Compose";
const OUTSIDE_INPUTS: &str = "Rustlook && !Input";

/// A command the user can run from the keyboard or the palette.
pub struct Command {
    /// The name used in `config.toml`, e.g. `archive`.
    pub id: &'static str,
    pub title: Text,
    /// Default keys. `secondary` stands for Command on macOS and Control elsewhere.
    pub keys: &'static [&'static str],
    pub action: fn() -> Box<dyn Action>,
    /// Builds the binding of the action to some keys in a key context.
    bind: fn(&'static str, &'static str) -> KeyBinding,
    /// Whether the keys also work while typing in a text input.
    pub in_inputs: bool,
    /// Whether the keys only work in the calendar, where they may stand for something else
    /// than in the mail.
    pub in_calendar: bool,
}

macro_rules! command {
    ($id:literal, $title:ident, $action:ident, [$($key:literal),*]) => {
        Command {
            id: $id,
            title: Text::$title,
            keys: &[$($key),*],
            action: || Box::new($action),
            bind: |keys, context| KeyBinding::new(keys, $action, Some(context)),
            in_inputs: false,
            in_calendar: false,
        }
    };
    ($id:literal, $title:ident, $action:ident, [$($key:literal),*], calendar) => {
        Command {
            id: $id,
            title: Text::$title,
            keys: &[$($key),*],
            action: || Box::new($action),
            bind: |keys, context| KeyBinding::new(keys, $action, Some(context)),
            in_inputs: false,
            in_calendar: true,
        }
    };
    ($id:literal, $title:ident, $action:ident, [$($key:literal),*], everywhere) => {
        Command {
            id: $id,
            title: Text::$title,
            keys: &[$($key),*],
            action: || Box::new($action),
            bind: |keys, context| KeyBinding::new(keys, $action, Some(context)),
            in_inputs: true,
            in_calendar: false,
        }
    };
}

pub const COMMANDS: &[Command] = &[
    command!("next", NextMessage, NextMessage, ["j"]),
    command!("previous", PreviousMessage, PreviousMessage, ["k"]),
    command!("open", OpenMessage, OpenMessage, ["enter"]),
    command!("archive", ArchiveMessage, ArchiveMessage, ["e"]),
    command!("delete", DeleteMessage, DeleteMessage, ["#", "delete"]),
    command!("toggle_read", ToggleRead, ToggleRead, ["u"]),
    command!("toggle_flag", ToggleFlag, ToggleFlag, ["s"]),
    command!("move", MoveToFolder, MoveToFolder, ["v"]),
    command!("reply", Reply, Reply, ["r"]),
    command!("reply_all", ReplyAll, ReplyAll, ["a"]),
    command!("forward", Forward, Forward, ["f"]),
    command!("reply_with_agent", ReplyWithAgent, ReplyWithAgent, ["w"]),
    command!("compose", Compose, Compose, ["c"]),
    command!("search", Search, Search, ["/"]),
    command!("go_inbox", GoToInbox, GoToInbox, ["g i"]),
    command!("go_sent", GoToSent, GoToSent, ["g s"]),
    command!("go_drafts", GoToDrafts, GoToDrafts, ["g d"]),
    command!("go_calendar", GoToCalendar, GoToCalendar, ["g c"]),
    command!(
        "calendar_today",
        CalendarToday,
        CalendarToday,
        ["t"],
        calendar
    ),
    command!(
        "calendar_previous",
        CalendarPrevious,
        CalendarPrevious,
        ["left"],
        calendar
    ),
    command!(
        "calendar_next",
        CalendarNext,
        CalendarNext,
        ["right"],
        calendar
    ),
    command!("calendar_day", CalendarDay, CalendarDay, ["d"], calendar),
    command!(
        "calendar_work_week",
        CalendarWorkWeek,
        CalendarWorkWeek,
        ["x"],
        calendar
    ),
    command!("calendar_week", CalendarWeek, CalendarWeek, ["w"], calendar),
    command!("next_mailbox", NextMailbox, NextMailbox, ["g m"]),
    command!("add_mailbox", AddMailbox, AddMailbox, []),
    command!("remove_mailbox", RemoveMailbox, RemoveMailbox, []),
    command!(
        "palette",
        CommandPalette,
        CommandPalette,
        ["secondary-k"],
        everywhere
    ),
    command!("refresh", Refresh, Refresh, ["secondary-r"], everywhere),
    command!("sign_in", SignIn, SignIn, []),
    command!(
        "send",
        SendMessage,
        SendMessage,
        ["secondary-enter"],
        everywhere
    ),
    command!(
        "attach",
        Attach,
        AttachFiles,
        ["secondary-shift-a"],
        everywhere
    ),
    command!(
        "remove_attachment",
        RemoveAttachment,
        RemoveAttachment,
        ["secondary-shift-backspace"],
        everywhere
    ),
    command!(
        "discard_draft",
        DiscardDraft,
        DiscardDraft,
        ["secondary-shift-d"],
        everywhere
    ),
    command!(
        "focus_folders",
        FocusFolders,
        FocusFolders,
        ["secondary-1"],
        everywhere
    ),
    command!(
        "focus_messages",
        FocusMessages,
        FocusMessages,
        ["secondary-2"],
        everywhere
    ),
    command!(
        "focus_reader",
        FocusReader,
        FocusReader,
        ["secondary-3"],
        everywhere
    ),
    command!("show_images", ShowImages, ShowImages, ["i"]),
    command!("trust_sender", AlwaysShowFrom, TrustSender, ["shift-i"]),
    command!("open_attachment", OpenAttachment, OpenAttachment, ["p"]),
    command!(
        "toggle_conversations",
        ToggleConversations,
        ToggleConversations,
        ["shift-g"]
    ),
    command!(
        "older_in_conversation",
        OlderInConversation,
        OlderInConversation,
        ["]"]
    ),
    command!(
        "newer_in_conversation",
        NewerInConversation,
        NewerInConversation,
        ["["]
    ),
    command!("open_in_outlook", OpenInOutlook, OpenInOutlook, ["o"]),
    command!("accept_meeting", AcceptMeeting, AcceptMeeting, ["y"]),
    command!(
        "tentative_meeting",
        TentativeMeeting,
        TentativeMeeting,
        ["t"]
    ),
    command!("decline_meeting", DeclineMeeting, DeclineMeeting, ["n"]),
    command!("follow_meeting", FollowMeeting, FollowMeeting, []),
    command!("propose_time", ProposeTime, ProposeTime, []),
    command!("remove_meeting", RemoveMeeting, RemoveMeeting, []),
    command!("join_meeting", JoinMeeting, JoinMeeting, []),
    command!("toggle_theme", ToggleTheme, ToggleTheme, []),
    command!("do_not_disturb", DoNotDisturb, ToggleDoNotDisturb, []),
    command!("update", UpdateRustlook, UpdateRustlook, []),
    command!(
        "settings",
        Settings,
        OpenSettings,
        ["secondary-,"],
        everywhere
    ),
    command!("quit", Quit, Quit, ["secondary-q"], everywhere),
];

/// `secondary-k` as GPUI wants it on this OS: `cmd-k` on macOS, `ctrl-k` elsewhere.
pub fn platform_keys(keys: &str, mac: bool) -> String {
    keys.split(' ')
        .map(|stroke| stroke.replace("secondary-", if mac { "cmd-" } else { "ctrl-" }))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Keys that have a name rather than a character.
const NAMED_KEYS: [&str; 16] = [
    "enter",
    "escape",
    "space",
    "tab",
    "backspace",
    "delete",
    "insert",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
    "menu",
];

/// Whether `keys` is something GPUI can bind: one or more keystrokes, each made of known
/// modifiers and then one character, a named key or a function key.
pub fn valid_keys(keys: &str) -> bool {
    let valid_stroke = |stroke: &str| {
        let Ok(parsed) = Keystroke::parse_with_os(stroke, OperatingSystem::Linux) else {
            return false;
        };
        let key = parsed.key.as_str();
        let function_key = key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number));
        key.chars().count() == 1 || NAMED_KEYS.contains(&key) || function_key
    };
    !keys.trim().is_empty() && keys.split_whitespace().all(valid_stroke)
}

/// The keys of every command after the overrides of the settings: command id to keys.
/// An override that names no command or is not a valid key is reported and ignored.
pub fn resolve(
    overrides: &BTreeMap<String, String>,
    mac: bool,
) -> (Vec<(&'static Command, Vec<String>)>, Vec<String>) {
    let mut problems = Vec::new();
    for (id, keys) in overrides {
        if !COMMANDS.iter().any(|command| command.id == id) {
            problems.push(format!("unknown command `{id}` in [keys]"));
        } else if !valid_keys(&platform_keys(keys, mac)) {
            problems.push(format!("`{keys}` is not a valid key for `{id}`"));
        }
    }
    let resolved = COMMANDS
        .iter()
        .map(|command| {
            let custom = overrides
                .get(command.id)
                .map(|keys| platform_keys(keys, mac))
                .filter(|keys| valid_keys(keys));
            let keys = match custom {
                Some(keys) => vec![keys],
                None => command
                    .keys
                    .iter()
                    .map(|keys| platform_keys(keys, mac))
                    .collect(),
            };
            (command, keys)
        })
        .collect();
    (resolved, problems)
}

/// The keys as the palette shows them: `⌘K` on macOS, `Ctrl+K` elsewhere, `g i` for a chord.
pub fn display_keys(keys: &str, mac: bool) -> String {
    let os = if mac {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    };
    keys.split_whitespace()
        .filter_map(|stroke| Keystroke::parse_with_os(stroke, os).ok())
        .map(|stroke| gpui_kit::component::kbd::Kbd::format(&stroke))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lets the app quit while no window is there to take the key: on macOS Rustlook can be in
/// front with its window closed, and its menu then answers. To be called after [`init`],
/// whose keys the menu shows.
pub fn quit_without_a_window(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    if cfg!(target_os = "macos") {
        cx.set_menus([Menu::new(rustlook_core::APP_NAME)
            .items([MenuItem::action(crate::i18n::t(Text::Quit), Quit)])]);
    }
}

/// Installs the key bindings. Returns what was wrong in the user's overrides.
pub fn init(cx: &mut App, overrides: &BTreeMap<String, String>) -> Vec<String> {
    let mac = cfg!(target_os = "macos");
    let (resolved, problems) = resolve(overrides, mac);
    let mut bindings = Vec::new();
    for (command, keys) in resolved {
        let context = if command.in_calendar {
            CALENDAR_CONTEXT
        } else if command.in_inputs {
            CONTEXT
        } else {
            OUTSIDE_INPUTS
        };
        for keys in keys {
            // `KeyBinding::new` wants static text; the keys were validated above.
            let keys: &'static str = Box::leak(keys.into_boxed_str());
            bindings.push((command.bind)(keys, context));
        }
    }
    bindings.extend([
        KeyBinding::new("escape", Escape, Some(CONTEXT)),
        // The arrows follow the pane that has the focus. The message list has its own.
        KeyBinding::new("down", NextMessage, Some(FOLDERS_CONTEXT)),
        KeyBinding::new("up", PreviousMessage, Some(FOLDERS_CONTEXT)),
        KeyBinding::new("enter", FocusMessages, Some(FOLDERS_CONTEXT)),
        KeyBinding::new("right", FocusMessages, Some(FOLDERS_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(READER_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(READER_CONTEXT)),
        KeyBinding::new("pagedown", ScrollPageDown, Some(READER_CONTEXT)),
        KeyBinding::new("pageup", ScrollPageUp, Some(READER_CONTEXT)),
        KeyBinding::new("home", ScrollToTop, Some(READER_CONTEXT)),
        KeyBinding::new("end", ScrollToBottom, Some(READER_CONTEXT)),
        KeyBinding::new("left", FocusMessages, Some(READER_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("pagedown", ScrollPageDown, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("pageup", ScrollPageUp, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("home", ScrollToTop, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("end", ScrollToBottom, Some(CALENDAR_CONTEXT)),
        // Space pages through the open message from anywhere, as in most mail clients.
        KeyBinding::new("space", ScrollPageDown, Some(OUTSIDE_INPUTS)),
        KeyBinding::new("shift-space", ScrollPageUp, Some(OUTSIDE_INPUTS)),
    ]);
    cx.bind_keys(bindings);
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys_of<'a>(resolved: &'a [(&'static Command, Vec<String>)], id: &str) -> &'a [String] {
        &resolved
            .iter()
            .find(|(command, _)| command.id == id)
            .unwrap()
            .1
    }

    #[test]
    fn the_keys_of_the_specification_are_the_defaults() {
        let (resolved, problems) = resolve(&BTreeMap::new(), false);
        assert!(problems.is_empty());
        for (id, keys) in [
            ("next", "j"),
            ("previous", "k"),
            ("open", "enter"),
            ("archive", "e"),
            ("toggle_read", "u"),
            ("toggle_flag", "s"),
            ("reply", "r"),
            ("reply_all", "a"),
            ("forward", "f"),
            ("compose", "c"),
            ("search", "/"),
            ("go_inbox", "g i"),
            ("go_sent", "g s"),
            ("go_drafts", "g d"),
            ("palette", "ctrl-k"),
        ] {
            assert_eq!(keys_of(&resolved, id), [keys], "{id}");
        }
        assert_eq!(keys_of(&resolved, "delete"), ["#", "delete"]);
        let (mac, _) = resolve(&BTreeMap::new(), true);
        assert_eq!(keys_of(&mac, "palette"), ["cmd-k"]);
    }

    #[test]
    fn every_default_key_is_valid_and_every_id_is_unique() {
        for mac in [false, true] {
            let (resolved, _) = resolve(&BTreeMap::new(), mac);
            for (command, keys) in &resolved {
                for keys in keys {
                    assert!(valid_keys(keys), "{} -> {keys}", command.id);
                }
            }
        }
        let mut ids: Vec<&str> = COMMANDS.iter().map(|command| command.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn settings_override_keys_and_mistakes_are_reported_not_fatal() {
        let overrides = BTreeMap::from([
            ("archive".to_owned(), "y".to_owned()),
            ("palette".to_owned(), "secondary-p".to_owned()),
            ("delete".to_owned(), "ctrl-banana".to_owned()),
            ("fly".to_owned(), "x".to_owned()),
        ]);
        let (resolved, problems) = resolve(&overrides, true);
        assert_eq!(keys_of(&resolved, "archive"), ["y"]);
        assert_eq!(keys_of(&resolved, "palette"), ["cmd-p"]);
        assert_eq!(
            keys_of(&resolved, "delete"),
            ["#", "delete"],
            "the default stays"
        );
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().any(|problem| problem.contains("fly")));
        assert!(problems.iter().any(|problem| problem.contains("delete")));
    }

    #[test]
    fn single_letters_stay_out_of_text_inputs() {
        for command in COMMANDS {
            let plain = command.keys.iter().any(|keys| !keys.contains("secondary-"));
            assert!(
                !(plain && command.in_inputs),
                "{} would fire while typing",
                command.id
            );
        }
    }
}

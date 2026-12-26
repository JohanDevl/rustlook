//! The settings of the mailbox, as Outlook on the web has them: which there are, where they
//! are kept together, and what each may be.
//!
//! This is the vocabulary the whole app shares. How Outlook Web reads and writes them is in
//! [`crate::owa::settings`], and nowhere else.

use std::collections::BTreeMap;

/// Settings the server keeps together: read with one call, and changed with one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Area {
    /// How messages are read and written.
    Mail,
    /// How the window shows them.
    Display,
    /// Finer choices of the window, kept in another place than [`Area::Display`].
    View,
    Calendar,
    /// Junk mail: whom to trust, whom to block.
    Junk,
    /// Automatic replies.
    Replies,
}

impl Area {
    pub const ALL: [Area; 6] = [
        Area::Mail,
        Area::Display,
        Area::View,
        Area::Calendar,
        Area::Junk,
        Area::Replies,
    ];

    /// The name of the area in logs and in the command-line tool.
    pub fn name(self) -> &'static str {
        match self {
            Area::Mail => "mail",
            Area::Display => "display",
            Area::View => "view",
            Area::Calendar => "calendar",
            Area::Junk => "junk",
            Area::Replies => "replies",
        }
    }
}

/// What a setting may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Toggle,
    /// One of these words, in the order they are shown.
    Choice(&'static [&'static str]),
    Number {
        min: i64,
        max: i64,
    },
    /// A few lines of plain text.
    Text,
    /// Addresses and domains.
    List,
    /// A date and time, in Unix milliseconds.
    Moment,
}

impl Kind {
    /// Whether `value` is something a setting of this kind may be.
    pub fn accepts(self, value: &Value) -> bool {
        match (self, value) {
            (Kind::Toggle, Value::Toggle(_))
            | (Kind::Text, Value::Text(_))
            | (Kind::List, Value::List(_))
            | (Kind::Moment, Value::Moment(_)) => true,
            (Kind::Choice(words), Value::Choice(word)) => words.contains(word),
            (Kind::Number { min, max }, Value::Number(number)) => (min..=max).contains(number),
            _ => false,
        }
    }
}

/// What a setting is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Toggle(bool),
    Choice(&'static str),
    Number(i64),
    Text(String),
    List(Vec<String>),
    Moment(i64),
}

macro_rules! keys {
    ($($area:ident { $($key:ident: $kind:expr;)* })*) => {
        /// A setting of the mailbox.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Key {
            $($($key,)*)*
        }

        impl Key {
            pub const ALL: &'static [Key] = &[$($(Key::$key,)*)*];

            /// Where the setting is kept.
            pub fn area(self) -> Area {
                match self {
                    $($(Key::$key => Area::$area,)*)*
                }
            }

            /// What the setting may be.
            pub fn kind(self) -> Kind {
                use Kind::*;
                match self {
                    $($(Key::$key => $kind,)*)*
                }
            }

            /// The name of the setting in logs and in the command-line tool.
            pub fn name(self) -> &'static str {
                match self {
                    $($(Key::$key => stringify!($key),)*)*
                }
            }
        }
    };
}

keys! {
    Mail {
        // What is shown once a message was moved or deleted.
        AfterRemoval: Choice(&["next", "previous", "list"]);
        MarkAsRead: Choice(&["delayed", "on_leaving", "never"]);
        // Seconds. None at all marks a message as soon as it is selected.
        MarkAsReadDelay: Number { min: 0, max: 30 };
        AlwaysShowBcc: Toggle;
        AlwaysShowFrom: Toggle;
        ComposeFormat: Choice(&["html", "text"]);
        EmptyDeletedItems: Toggle;
        ReadReceipts: Choice(&["ask", "always", "never"]);
        AccessibleContent: Toggle;
        SenderFirst: Toggle;
        MessagePreview: Toggle;
        AttachmentPreviews: Toggle;
        LinkPreviews: Toggle;
        ReplyAll: Toggle;
        // Seconds.
        UndoSend: Number { min: 0, max: 30 };
        ForgottenAttachments: Toggle;
        ActionConfirmations: Toggle;
        SuggestedReplies: Toggle;
        Shortcuts: Choice(&["outlook", "outlook_com", "gmail", "yahoo", "off"]);
    }
    Display {
        FocusedInbox: Toggle;
        Density: Choice(&["full", "medium", "compact"]);
        Grouping: Choice(&["conversations", "messages"]);
        // Where the newest message of a conversation is.
        ConversationOrder: Choice(&["newest_first", "newest_last"]);
        ReadingPane: Choice(&["right", "bottom", "off"]);
    }
    View {
        DateHeaders: Toggle;
        SenderPictures: Toggle;
        ShowFavorites: Toggle;
        KeepUnreadInFilter: Toggle;
        SwipeLeft: Choice(&["none", "delete", "archive", "pin", "read", "flag"]);
        SwipeRight: Choice(&["none", "delete", "archive", "pin", "read", "flag"]);
        KeepNotifications: Toggle;
    }
    Calendar {
        WeekStart: Choice(&["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"]);
        WorksMonday: Toggle;
        WorksTuesday: Toggle;
        WorksWednesday: Toggle;
        WorksThursday: Toggle;
        WorksFriday: Toggle;
        WorksSaturday: Toggle;
        WorksSunday: Toggle;
        // Minutes after midnight.
        WorkStarts: Number { min: 0, max: 1439 };
        WorkEnds: Number { min: 0, max: 1439 };
        WeekNumbers: Toggle;
        FirstWeek: Choice(&["first_day", "four_days", "full_week"]);
        // Minutes before the event.
        DefaultReminder: Number { min: 0, max: 40320 };
        // Minutes.
        DefaultDuration: Number { min: 0, max: 1440 };
        DeleteAnsweredInvitations: Toggle;
        DeclineConflicts: Toggle;
        ShowDeclinedEvents: Toggle;
        Weather: Toggle;
        WeatherUnit: Choice(&["local", "celsius", "fahrenheit"]);
        AgendaMail: Toggle;
        // What colleagues see of where one works.
        SharedLocation: Choice(&["nothing", "general", "desk"]);
    }
    Junk {
        SafeSendersOnly: Toggle;
        TrustContacts: Toggle;
        BlockedSenders: List;
        SafeSenders: List;
        SafeMailingLists: List;
    }
    Replies {
        ReplyState: Choice(&["off", "on", "scheduled"]);
        ReplyFrom: Moment;
        ReplyUntil: Moment;
        ReplyInside: Text;
        ReplyAudience: Choice(&["nobody", "contacts", "everybody"]);
        ReplyOutside: Text;
        ReplyBlocksCalendar: Toggle;
        ReplyDeclinesNew: Toggle;
        ReplyCancelsMeetings: Toggle;
    }
}

/// The settings of a mailbox, or some of them. One the server does not have is not there.
pub type Settings = BTreeMap<Key, Value>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_area_has_settings_and_every_choice_has_words() {
        for area in Area::ALL {
            assert!(Key::ALL.iter().any(|key| key.area() == area), "{area:?}");
        }
        for key in Key::ALL {
            if let Kind::Choice(words) = key.kind() {
                assert!(words.len() > 1, "{key:?}");
                assert!(key.kind().accepts(&Value::Choice(words[0])));
            }
        }
    }

    #[test]
    fn a_value_of_another_kind_is_not_accepted() {
        assert!(Key::UndoSend.kind().accepts(&Value::Number(10)));
        assert!(!Key::UndoSend.kind().accepts(&Value::Number(31)));
        assert!(!Key::UndoSend.kind().accepts(&Value::Toggle(true)));
        assert!(!Key::Density.kind().accepts(&Value::Choice("huge")));
        assert!(Key::ReplyInside.kind().accepts(&Value::Text("Away".into())));
    }
}

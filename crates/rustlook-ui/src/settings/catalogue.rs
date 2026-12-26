//! The settings of the mailbox as the window shows them: the pages of Outlook on the web,
//! in its order, with what each setting is called and what it does.
//!
//! Outlook has editors of its own for some of them (rules, signatures, categories…). Those
//! are listed too, and open there.

use gpui_kit::assets::IconName;
use rustlook_core::source::Key;

use crate::i18n::{Pair, Text};

/// A line of a page.
#[derive(Debug, Clone, Copy)]
pub enum Line {
    Setting {
        key: Key,
        title: Pair,
        help: Option<Pair>,
        /// Whether Rustlook itself does not follow the setting.
        web_only: bool,
    },
    /// The days of work, on one line.
    Days { title: Pair },
    /// Something Outlook on the web has an editor for, and where.
    Link {
        title: Pair,
        help: Pair,
        path: &'static str,
    },
}

pub struct Group {
    pub title: Option<Pair>,
    pub lines: &'static [Line],
}

pub struct Page {
    pub title: Pair,
    pub icon: IconName,
    /// Where the same page is in Outlook on the web.
    pub path: &'static str,
    pub groups: &'static [Group],
}

pub struct Section {
    pub title: Pair,
    pub pages: &'static [Page],
}

/// The days of the week, from Monday.
pub const DAYS: [(Key, Pair); 7] = [
    (Key::WorksMonday, Pair("Mon", "Lun")),
    (Key::WorksTuesday, Pair("Tue", "Mar")),
    (Key::WorksWednesday, Pair("Wed", "Mer")),
    (Key::WorksThursday, Pair("Thu", "Jeu")),
    (Key::WorksFriday, Pair("Fri", "Ven")),
    (Key::WorksSaturday, Pair("Sat", "Sam")),
    (Key::WorksSunday, Pair("Sun", "Dim")),
];

/// A setting that acts wherever the mailbox is read, Rustlook included.
const fn set(key: Key, title: Pair, help: Pair) -> Line {
    Line::Setting {
        key,
        title,
        help: Some(help),
        web_only: false,
    }
}

const fn plain(key: Key, title: Pair) -> Line {
    Line::Setting {
        key,
        title,
        help: None,
        web_only: false,
    }
}

/// A setting Rustlook does not follow yet, or has no use for.
const fn web(key: Key, title: Pair) -> Line {
    Line::Setting {
        key,
        title,
        help: None,
        web_only: true,
    }
}

const fn link(title: Pair, help: Pair, path: &'static str) -> Line {
    Line::Link { title, help, path }
}

pub const SECTIONS: &[Section] = &[
    Section {
        title: Pair("Outlook: General", "Outlook : Général"),
        pages: &[
            Page {
                title: Pair("Notifications", "Notifications"),
                icon: IconName::Bell,
                path: "general/notifications",
                groups: &[Group {
                    title: None,
                    lines: &[
                        web(
                            Key::ActionConfirmations,
                            Pair(
                                "Confirm what was just done",
                                "Confirmer ce qui vient d'être fait",
                            ),
                        ),
                        web(
                            Key::KeepNotifications,
                            Pair(
                                "Keep the latest notification on screen",
                                "Garder la dernière notification à l'écran",
                            ),
                        ),
                    ],
                }],
            },
            Page {
                title: Pair("Accessibility and keys", "Accessibilité et clavier"),
                icon: IconName::Accessibility,
                path: "general/accessibility",
                groups: &[Group {
                    title: None,
                    lines: &[
                        web(
                            Key::AccessibleContent,
                            Pair(
                                "Ask senders for accessible content",
                                "Demander des contenus accessibles aux expéditeurs",
                            ),
                        ),
                        web(
                            Key::Shortcuts,
                            Pair("Keyboard shortcuts", "Raccourcis clavier"),
                        ),
                    ],
                }],
            },
            Page {
                title: Pair("More general settings", "Autres réglages généraux"),
                icon: IconName::Ellipsis,
                path: "general",
                groups: &[Group {
                    title: None,
                    lines: &[
                        link(
                            Pair("Language and time", "Langue et heure"),
                            Pair(
                                "Language of Outlook, formats of dates and times, time zone",
                                "Langue d'Outlook, formats de date et d'heure, fuseau horaire",
                            ),
                            "general/timeAndLanguage",
                        ),
                        link(
                            Pair("Theme", "Thème"),
                            Pair(
                                "Colours of Outlook on the web",
                                "Couleurs d'Outlook sur le web",
                            ),
                            "general/appearance",
                        ),
                        link(
                            Pair("Categories", "Catégories"),
                            Pair("Names and colours", "Noms et couleurs"),
                            "general/categories",
                        ),
                        link(
                            Pair("Storage", "Stockage"),
                            Pair(
                                "Room used by each folder",
                                "Place occupée par chaque dossier",
                            ),
                            "general/storage",
                        ),
                        link(
                            Pair("Search", "Recherche"),
                            Pair(
                                "Scope, order of the results, history",
                                "Portée, ordre des résultats, historique",
                            ),
                            "general/search",
                        ),
                        link(
                            Pair("Start-up", "Démarrage"),
                            Pair(
                                "What Outlook opens again when it starts",
                                "Ce qu'Outlook rouvre en démarrant",
                            ),
                            "general/startUp",
                        ),
                        link(
                            Pair("Distribution groups", "Groupes de distribution"),
                            Pair(
                                "The groups you own or belong to",
                                "Les groupes dont vous êtes propriétaire ou membre",
                            ),
                            "general/distributionGroups",
                        ),
                        link(
                            Pair("Privacy and the rest", "Confidentialité et le reste"),
                            Pair(
                                "Pictures from the web, exported data, version",
                                "Images du web, export des données, version",
                            ),
                            "general",
                        ),
                    ],
                }],
            },
        ],
    },
    Section {
        title: Pair("Outlook: Mail", "Outlook : Courrier"),
        pages: &[
            Page {
                title: Pair("Layout", "Disposition"),
                icon: IconName::PanelsTopLeft,
                path: "mail/messageList",
                groups: &[
                    Group {
                        title: Some(Pair("Message list", "Liste des messages")),
                        lines: &[
                            plain(
                                Key::Density,
                                Pair("Space between lines", "Espace entre les lignes"),
                            ),
                            plain(
                                Key::SenderFirst,
                                Pair(
                                    "Sender above the subject",
                                    "Expéditeur au-dessus de l'objet",
                                ),
                            ),
                            plain(
                                Key::MessagePreview,
                                Pair(
                                    "Show the first words of the message",
                                    "Afficher les premiers mots du message",
                                ),
                            ),
                            plain(
                                Key::SenderPictures,
                                Pair(
                                    "Show the picture of the sender",
                                    "Afficher la photo de l'expéditeur",
                                ),
                            ),
                            plain(
                                Key::DateHeaders,
                                Pair("Group by date", "Regrouper par date"),
                            ),
                            web(
                                Key::AttachmentPreviews,
                                Pair(
                                    "Show the attachments under the message",
                                    "Afficher les pièces jointes sous le message",
                                ),
                            ),
                            web(
                                Key::KeepUnreadInFilter,
                                Pair(
                                    "Keep a message in the unread filter once it is read",
                                    "Garder un message lu dans le filtre des non lus",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Focused Inbox", "Boîte de réception Prioritaire")),
                        lines: &[Line::Setting {
                            key: Key::FocusedInbox,
                            title: Pair(
                                "Sort mail into Focused and Other",
                                "Trier le courrier en Prioritaire et Autres",
                            ),
                            help: Some(Pair(
                                "Rustlook shows the two together.",
                                "Rustlook montre les deux ensemble.",
                            )),
                            web_only: true,
                        }],
                    },
                    Group {
                        title: Some(Pair("Conversations", "Conversations")),
                        lines: &[
                            Line::Setting {
                                key: Key::Grouping,
                                title: Pair("Lines of the list", "Lignes de la liste"),
                                help: Some(Pair(
                                    "Rustlook has its own choice, in Reading.",
                                    "Rustlook a son propre choix, dans Lecture.",
                                )),
                                web_only: true,
                            },
                            web(
                                Key::ConversationOrder,
                                Pair(
                                    "Order in the reading pane",
                                    "Ordre dans le volet de lecture",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Panes", "Volets")),
                        lines: &[
                            web(Key::ReadingPane, Pair("Reading pane", "Volet de lecture")),
                            web(
                                Key::ShowFavorites,
                                Pair(
                                    "Show the favourites above the folders",
                                    "Afficher les favoris au-dessus des dossiers",
                                ),
                            ),
                        ],
                    },
                ],
            },
            Page {
                title: Pair("Compose and reply", "Composer et répondre"),
                icon: IconName::PenLine,
                path: "mail/messageContent",
                groups: &[
                    Group {
                        title: Some(Pair("New messages", "Nouveaux messages")),
                        lines: &[
                            plain(
                                Key::AlwaysShowBcc,
                                Pair(
                                    "Always show the Bcc field",
                                    "Toujours afficher le champ Cci",
                                ),
                            ),
                            web(
                                Key::AlwaysShowFrom,
                                Pair(
                                    "Always show the From field",
                                    "Toujours afficher le champ De",
                                ),
                            ),
                            web(Key::ComposeFormat, Pair("Format", "Format")),
                            web(
                                Key::LinkPreviews,
                                Pair("Preview the links I write", "Aperçu des liens que j'écris"),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Replying and sending", "Réponse et envoi")),
                        lines: &[
                            web(
                                Key::ReplyAll,
                                Pair("Reply to all by default", "Répondre à tous par défaut"),
                            ),
                            web(
                                Key::SuggestedReplies,
                                Pair("Suggest short replies", "Suggérer des réponses courtes"),
                            ),
                            Line::Setting {
                                key: Key::UndoSend,
                                title: Pair("Time to undo a send", "Délai pour annuler un envoi"),
                                help: Some(Pair(
                                    "Rustlook asks before each send instead.",
                                    "Rustlook demande plutôt avant chaque envoi.",
                                )),
                                web_only: true,
                            },
                            web(
                                Key::ForgottenAttachments,
                                Pair(
                                    "Warn about a forgotten attachment",
                                    "Avertir d'une pièce jointe oubliée",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("More", "Autres")),
                        lines: &[link(
                            Pair("Signatures and fonts", "Signatures et polices"),
                            Pair(
                                "Signatures, font of new messages",
                                "Signatures, police des nouveaux messages",
                            ),
                            "mail/messageContent",
                        )],
                    },
                ],
            },
            Page {
                title: Pair("Message handling", "Gestion des messages"),
                icon: IconName::MailOpen,
                path: "mail/handling",
                groups: &[
                    Group {
                        title: Some(Pair("Marking as read", "Marquer comme lu")),
                        lines: &[
                            plain(Key::MarkAsRead, Pair("When", "Quand")),
                            set(
                                Key::MarkAsReadDelay,
                                Pair("Seconds before", "Secondes avant"),
                                Pair(
                                    "For the first choice above. 0 marks at once.",
                                    "Pour le premier choix ci-dessus. 0 marque tout de suite.",
                                ),
                            ),
                            web(
                                Key::ReadReceipts,
                                Pair(
                                    "When a sender asks for a read receipt",
                                    "Quand un expéditeur demande un accusé de lecture",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Moving and deleting", "Déplacer et supprimer")),
                        lines: &[
                            plain(
                                Key::AfterRemoval,
                                Pair(
                                    "After moving or deleting a message",
                                    "Après avoir déplacé ou supprimé un message",
                                ),
                            ),
                            web(
                                Key::EmptyDeletedItems,
                                Pair(
                                    "Empty the deleted items when signing out",
                                    "Vider les éléments supprimés à la déconnexion",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Swiping a message", "Balayer un message")),
                        lines: &[
                            web(Key::SwipeRight, Pair("To the right", "Vers la droite")),
                            web(Key::SwipeLeft, Pair("To the left", "Vers la gauche")),
                        ],
                    },
                ],
            },
            Page {
                title: Pair("Junk email", "Courrier indésirable"),
                icon: IconName::ShieldAlert,
                path: "mail/junkEmail",
                groups: &[
                    Group {
                        title: Some(Pair("Filter", "Filtre")),
                        lines: &[
                            plain(
                                Key::SafeSendersOnly,
                                Pair(
                                    "Only trust mail from the safe lists",
                                    "Ne faire confiance qu'aux listes approuvées",
                                ),
                            ),
                            plain(
                                Key::TrustContacts,
                                Pair("Trust my contacts", "Faire confiance à mes contacts"),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Lists", "Listes")),
                        lines: &[
                            set(
                                Key::BlockedSenders,
                                Pair(
                                    "Blocked senders and domains",
                                    "Expéditeurs et domaines bloqués",
                                ),
                                Pair(
                                    "One address or domain per line",
                                    "Une adresse ou un domaine par ligne",
                                ),
                            ),
                            set(
                                Key::SafeSenders,
                                Pair(
                                    "Safe senders and domains",
                                    "Expéditeurs et domaines approuvés",
                                ),
                                Pair(
                                    "One address or domain per line",
                                    "Une adresse ou un domaine par ligne",
                                ),
                            ),
                            set(
                                Key::SafeMailingLists,
                                Pair("Safe mailing lists", "Listes de diffusion approuvées"),
                                Pair(
                                    "One address or domain per line",
                                    "Une adresse ou un domaine par ligne",
                                ),
                            ),
                        ],
                    },
                ],
            },
            Page {
                title: Pair("Automatic replies", "Réponses automatiques"),
                icon: IconName::CalendarOff,
                path: "mail/automaticReplies",
                groups: &[
                    Group {
                        title: None,
                        lines: &[
                            plain(
                                Key::ReplyState,
                                Pair("Automatic replies", "Réponses automatiques"),
                            ),
                            set(
                                Key::ReplyFrom,
                                Pair("From", "Du"),
                                Pair(
                                    "Year-month-day hour:minutes",
                                    "Année-mois-jour heure:minutes",
                                ),
                            ),
                            set(
                                Key::ReplyUntil,
                                Pair("Until", "Au"),
                                Pair(
                                    "Year-month-day hour:minutes",
                                    "Année-mois-jour heure:minutes",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("In the meantime", "Pendant ce temps")),
                        lines: &[
                            plain(
                                Key::ReplyBlocksCalendar,
                                Pair("Block my calendar", "Bloquer mon calendrier"),
                            ),
                            plain(
                                Key::ReplyDeclinesNew,
                                Pair(
                                    "Decline new invitations",
                                    "Refuser les nouvelles invitations",
                                ),
                            ),
                            plain(
                                Key::ReplyCancelsMeetings,
                                Pair(
                                    "Decline and cancel my meetings",
                                    "Refuser et annuler mes réunions",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Messages", "Messages")),
                        lines: &[
                            set(
                                Key::ReplyInside,
                                Pair("To my organization", "À mon organisation"),
                                Pair(
                                    "Plain text: editing it here drops its colours and links",
                                    "Texte brut : le modifier ici retire ses couleurs et ses liens",
                                ),
                            ),
                            plain(
                                Key::ReplyAudience,
                                Pair(
                                    "Outside my organization, answer",
                                    "Hors de mon organisation, répondre à",
                                ),
                            ),
                            set(
                                Key::ReplyOutside,
                                Pair("To the others", "Aux autres"),
                                Pair(
                                    "Plain text: editing it here drops its colours and links",
                                    "Texte brut : le modifier ici retire ses couleurs et ses liens",
                                ),
                            ),
                        ],
                    },
                ],
            },
            Page {
                title: Pair("More mail settings", "Autres réglages du courrier"),
                icon: IconName::Ellipsis,
                path: "mail",
                groups: &[
                    Group {
                        title: Some(Pair("Sorting mail", "Trier le courrier")),
                        lines: &[
                            link(
                                Pair("Rules", "Règles"),
                                Pair(
                                    "What happens to a message when it arrives",
                                    "Ce que devient un message à son arrivée",
                                ),
                                "mail/rules",
                            ),
                            link(
                                Pair("Sweep", "Ranger"),
                                Pair(
                                    "Clean-ups that run every day",
                                    "Nettoyages faits chaque jour",
                                ),
                                "mail/sweep",
                            ),
                            link(
                                Pair("Conditional formatting", "Mise en forme conditionnelle"),
                                Pair(
                                    "Colours for some messages of the list",
                                    "Couleurs pour certains messages de la liste",
                                ),
                                "mail/conditionalFormatting",
                            ),
                            link(
                                Pair("Search folders", "Dossiers de recherche"),
                                Pair("Searches kept as folders", "Recherches gardées en dossiers"),
                                "mail/searchFolders",
                            ),
                            link(
                                Pair("Retention policies", "Stratégies de rétention"),
                                Pair(
                                    "How long messages are kept",
                                    "Combien de temps les messages sont gardés",
                                ),
                                "mail/retentionPolicies",
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Writing and acting", "Écrire et agir")),
                        lines: &[
                            link(
                                Pair("Quick steps", "Actions rapides"),
                                Pair(
                                    "Several actions in one click",
                                    "Plusieurs actions en un clic",
                                ),
                                "mail/quickSteps",
                            ),
                            link(
                                Pair("Customize actions", "Personnaliser les actions"),
                                Pair(
                                    "Buttons of the messages and of the toolbar",
                                    "Boutons des messages et de la barre d'outils",
                                ),
                                "mail/surfaceActions",
                            ),
                            link(
                                Pair("Text suggestions", "Suggestions de texte"),
                                Pair(
                                    "What Outlook proposes while you write",
                                    "Ce qu'Outlook propose pendant l'écriture",
                                ),
                                "mail/smartSuggestions",
                            ),
                            link(
                                Pair("Attachments", "Pièces jointes"),
                                Pair(
                                    "Files or links, cloud storage",
                                    "Fichiers ou liens, stockage en ligne",
                                ),
                                "mail/attachments",
                            ),
                            link(
                                Pair("Templates", "Modèles"),
                                Pair("Texts to use again", "Textes à réutiliser"),
                                "mail/templates",
                            ),
                            link(
                                Pair("S/MIME", "S/MIME (signature et chiffrement)"),
                                Pair(
                                    "Signing and encrypting messages",
                                    "Signer et chiffrer les messages",
                                ),
                                "mail/smime",
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Accounts", "Comptes")),
                        lines: &[
                            link(
                                Pair("Forwarding", "Transfert automatique"),
                                Pair(
                                    "Send a copy of the mail to another address",
                                    "Envoyer une copie du courrier à une autre adresse",
                                ),
                                "mail/forwarding",
                            ),
                            link(
                                Pair("Sync email", "Synchroniser le courrier"),
                                Pair("Aliases, POP and IMAP", "Alias, POP et IMAP"),
                                "mail/accounts",
                            ),
                            link(
                                Pair("Groups", "Groupes"),
                                Pair("Mail you send to a group", "Courrier envoyé à un groupe"),
                                "mail/groups",
                            ),
                        ],
                    },
                ],
            },
        ],
    },
    Section {
        title: Pair("Outlook: Calendar", "Outlook : Calendrier"),
        pages: &[
            Page {
                title: Pair("View", "Affichage"),
                icon: IconName::CalendarDays,
                path: "calendar/view",
                groups: &[Group {
                    title: None,
                    lines: &[
                        web(
                            Key::WeekStart,
                            Pair("The week starts on", "La semaine commence le"),
                        ),
                        web(
                            Key::WeekNumbers,
                            Pair("Show week numbers", "Afficher les numéros de semaine"),
                        ),
                        web(
                            Key::FirstWeek,
                            Pair(
                                "The first week of the year is",
                                "La première semaine de l'année est",
                            ),
                        ),
                        web(
                            Key::ShowDeclinedEvents,
                            Pair(
                                "Keep the events I declined",
                                "Garder les événements que j'ai refusés",
                            ),
                        ),
                    ],
                }],
            },
            Page {
                title: Pair("Work hours and location", "Horaires et lieu de travail"),
                icon: IconName::Clock,
                path: "calendar/workSchedule",
                groups: &[
                    Group {
                        title: Some(Pair("Hours", "Horaires")),
                        lines: &[
                            Line::Days {
                                title: Pair("Days of work", "Jours de travail"),
                            },
                            plain(Key::WorkStarts, Pair("Start", "Début")),
                            plain(Key::WorkEnds, Pair("End", "Fin")),
                            link(
                                Pair("A schedule for each day", "Un horaire par jour"),
                                Pair(
                                    "Different hours or places from one day to the next",
                                    "Des heures ou des lieux différents selon les jours",
                                ),
                                "calendar/workSchedule",
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Location", "Lieu")),
                        lines: &[plain(
                            Key::SharedLocation,
                            Pair("Colleagues can see", "Mes collègues peuvent voir"),
                        )],
                    },
                ],
            },
            Page {
                title: Pair("Events and invitations", "Événements et invitations"),
                icon: IconName::CalendarCheck,
                path: "calendar/eventAndInvitations",
                groups: &[
                    Group {
                        title: Some(Pair("Events I create", "Événements que je crée")),
                        lines: &[
                            web(Key::DefaultReminder, Pair("Reminder", "Rappel")),
                            web(Key::DefaultDuration, Pair("Duration", "Durée")),
                        ],
                    },
                    Group {
                        title: Some(Pair("Invitations", "Invitations reçues")),
                        lines: &[
                            web(
                                Key::DeleteAnsweredInvitations,
                                Pair(
                                    "Delete an invitation once it is answered",
                                    "Supprimer une invitation une fois la réponse donnée",
                                ),
                            ),
                            plain(
                                Key::DeclineConflicts,
                                Pair(
                                    "Decline by itself when I am busy",
                                    "Refuser automatiquement quand je suis occupé",
                                ),
                            ),
                        ],
                    },
                    Group {
                        title: Some(Pair("Daily summary", "Résumé quotidien")),
                        lines: &[plain(
                            Key::AgendaMail,
                            Pair(
                                "Receive the agenda of the day by mail",
                                "Recevoir l'agenda du jour par mail",
                            ),
                        )],
                    },
                ],
            },
            Page {
                title: Pair("Weather", "Météo"),
                icon: IconName::CloudSun,
                path: "calendar/weather",
                groups: &[Group {
                    title: None,
                    lines: &[
                        web(
                            Key::Weather,
                            Pair(
                                "Show the weather in the calendar",
                                "Afficher la météo dans le calendrier",
                            ),
                        ),
                        web(Key::WeatherUnit, Pair("Unit", "Unité")),
                        link(
                            Pair("Places", "Lieux"),
                            Pair("Up to five", "Jusqu'à cinq"),
                            "calendar/weather",
                        ),
                    ],
                }],
            },
            Page {
                title: Pair("More calendar settings", "Autres réglages du calendrier"),
                icon: IconName::Ellipsis,
                path: "calendar",
                groups: &[Group {
                    title: None,
                    lines: &[
                        link(
                            Pair("Events from email", "Événements issus du courrier"),
                            Pair("Flights, hotels, parcels…", "Vols, hôtels, colis…"),
                            "calendar/calendarInEmail",
                        ),
                        link(
                            Pair("Shared calendars", "Calendriers partagés"),
                            Pair("Share or publish", "Partager ou publier"),
                            "calendar/SharedCalendars",
                        ),
                        link(
                            Pair("Conditional formatting", "Mise en forme conditionnelle"),
                            Pair(
                                "Colours for some events",
                                "Couleurs pour certains événements",
                            ),
                            "calendar/calendarConditionalFormatting",
                        ),
                        link(
                            Pair("Bookings page", "Page de réservation"),
                            Pair(
                                "Let others book time with you",
                                "Laisser les autres réserver du temps avec vous",
                            ),
                            "calendar/pbp",
                        ),
                        link(
                            Pair("Customize actions", "Personnaliser les actions"),
                            Pair("Buttons of the events", "Boutons des événements"),
                            "calendar/calendarSurfaceActions",
                        ),
                    ],
                }],
            },
        ],
    },
    Section {
        title: Pair("Outlook: People", "Outlook : Contacts"),
        pages: &[Page {
            title: Pair("People and sharing", "Contacts et partage"),
            icon: IconName::Users,
            path: "people/viewActions",
            groups: &[Group {
                title: None,
                lines: &[
                    link(
                        Pair("View", "Affichage des contacts"),
                        Pair(
                            "Contacts by first or last name",
                            "Contacts par prénom ou par nom",
                        ),
                        "people/viewActions",
                    ),
                    link(
                        Pair("Accounts and sharing", "Comptes et partage"),
                        Pair(
                            "Mailboxes and calendars shared with you or by you",
                            "Boîtes et calendriers partagés avec vous ou par vous",
                        ),
                        "accounts",
                    ),
                ],
            }],
        }],
    },
];

/// What a word of a choice is called.
pub fn word(key: Key, word: &str) -> Pair {
    match (key, word) {
        (Key::AfterRemoval, "next") => Pair("Open the next message", "Ouvrir le message suivant"),
        (Key::AfterRemoval, "previous") => {
            Pair("Open the previous message", "Ouvrir le message précédent")
        }
        (Key::AfterRemoval, "list") => Pair("Go back to the list", "Revenir à la liste"),
        (Key::MarkAsRead, "delayed") => Pair("Once it is open", "Une fois ouvert"),
        (Key::MarkAsRead, "on_leaving") => Pair(
            "When another one is selected",
            "Quand un autre est sélectionné",
        ),
        (Key::MarkAsRead, "never") => Pair("Never by itself", "Jamais automatiquement"),
        (Key::ComposeFormat, "html") => Pair("HTML", "HTML (mis en forme)"),
        (Key::ComposeFormat, "text") => Pair("Plain text", "Texte brut"),
        (Key::ReadReceipts, "ask") => Pair("Ask me", "Me demander"),
        (Key::ReadReceipts, "always") => Pair("Always send one", "Toujours l'envoyer"),
        (Key::ReadReceipts, "never") => Pair("Never send one", "Ne jamais l'envoyer"),
        (Key::Density, "full") => Pair("Roomy", "Spacieux"),
        (Key::Density, "medium") => Pair("Cozy", "Confortable"),
        (Key::Density, "compact") => Pair("Compact", "Compact (serré)"),
        (Key::Grouping, "conversations") => Pair("Conversations", "Des conversations"),
        (Key::Grouping, "messages") => Pair("Messages", "Des messages"),
        (Key::ConversationOrder, "newest_first") => Pair("Newest on top", "Plus récent en haut"),
        (Key::ConversationOrder, "newest_last") => {
            Pair("Newest at the bottom", "Plus récent en bas")
        }
        (Key::ReadingPane, "right") => Pair("On the right", "À droite"),
        (Key::ReadingPane, "bottom") => Pair("At the bottom", "En bas"),
        (Key::ReadingPane, "off") => Pair("Hidden", "Masqué"),
        (Key::Shortcuts, "outlook") => Pair("Outlook", "Ceux d'Outlook"),
        (Key::Shortcuts, "outlook_com") => Pair("Outlook.com", "Ceux d'Outlook.com"),
        (Key::Shortcuts, "gmail") => Pair("Gmail", "Ceux de Gmail"),
        (Key::Shortcuts, "yahoo") => Pair("Yahoo! Mail", "Ceux de Yahoo! Mail"),
        (Key::Shortcuts, "off") => Pair("None", "Aucun"),
        (Key::SwipeLeft | Key::SwipeRight, "none") => Pair("Nothing", "Rien"),
        (Key::SwipeLeft | Key::SwipeRight, "delete") => Pair("Delete", "Supprimer"),
        (Key::SwipeLeft | Key::SwipeRight, "archive") => Pair("Archive", "Archiver"),
        (Key::SwipeLeft | Key::SwipeRight, "pin") => Pair("Pin", "Épingler"),
        (Key::SwipeLeft | Key::SwipeRight, "read") => Pair("Read or unread", "Lu ou non lu"),
        (Key::SwipeLeft | Key::SwipeRight, "flag") => Pair("Flag", "Suivi"),
        (Key::WeekStart, "monday") => Pair("Monday", "Lundi"),
        (Key::WeekStart, "tuesday") => Pair("Tuesday", "Mardi"),
        (Key::WeekStart, "wednesday") => Pair("Wednesday", "Mercredi"),
        (Key::WeekStart, "thursday") => Pair("Thursday", "Jeudi"),
        (Key::WeekStart, "friday") => Pair("Friday", "Vendredi"),
        (Key::WeekStart, "saturday") => Pair("Saturday", "Samedi"),
        (Key::WeekStart, "sunday") => Pair("Sunday", "Dimanche"),
        (Key::FirstWeek, "first_day") => Pair("The one with January 1", "Celle du 1er janvier"),
        (Key::FirstWeek, "four_days") => {
            Pair("The first with four days", "La première de quatre jours")
        }
        (Key::FirstWeek, "full_week") => Pair("The first full week", "La première complète"),
        (Key::WeatherUnit, "local") => Pair("As usual here", "Selon la région"),
        (Key::WeatherUnit, "celsius") => Pair("Celsius", "Degrés Celsius"),
        (Key::WeatherUnit, "fahrenheit") => Pair("Fahrenheit", "Degrés Fahrenheit"),
        (Key::SharedLocation, "nothing") => Pair("Nothing", "Rien"),
        (Key::SharedLocation, "general") => Pair("Office or remote", "Au bureau ou à distance"),
        (Key::SharedLocation, "desk") => Pair("Building and desk", "Bâtiment et bureau"),
        (Key::ReplyState, "off") => Pair("Off", "Désactivées"),
        (Key::ReplyState, "on") => Pair("On until I stop them", "Activées jusqu'à l'arrêt"),
        (Key::ReplyState, "scheduled") => Pair("On between two dates", "Activées entre deux dates"),
        (Key::ReplyAudience, "nobody") => Pair("Nobody", "Personne"),
        (Key::ReplyAudience, "contacts") => Pair("My contacts", "Mes contacts"),
        (Key::ReplyAudience, "everybody") => Pair("Everybody", "Tout le monde"),
        _ => Pair("?", "?"),
    }
}

/// The title of a setting, to name it outside its page.
pub fn title(key: Key) -> &'static str {
    if let Some((_, day)) = DAYS.iter().find(|(day, _)| *day == key) {
        return day.t();
    }
    lines()
        .find_map(|line| match line {
            Line::Setting {
                key: found, title, ..
            } if *found == key => Some(title.t()),
            _ => None,
        })
        .unwrap_or(crate::i18n::t(Text::Settings))
}

fn lines() -> impl Iterator<Item = &'static Line> {
    SECTIONS
        .iter()
        .flat_map(|section| section.pages)
        .flat_map(|page| page.groups)
        .flat_map(|group| group.lines)
}

#[cfg(test)]
mod tests {
    use rustlook_core::source::Kind;

    use super::*;

    #[test]
    fn every_setting_is_shown_once() {
        for key in Key::ALL {
            let shown = lines()
                .filter(|line| matches!(line, Line::Setting { key: found, .. } if found == key))
                .count()
                + DAYS.iter().filter(|(day, _)| day == key).count();
            assert_eq!(shown, 1, "{key:?}");
        }
        let days = lines().filter(|line| matches!(line, Line::Days { .. }));
        assert_eq!(days.count(), 1);
    }

    #[test]
    fn every_choice_has_a_name_of_its_own() {
        for key in Key::ALL {
            let Kind::Choice(words) = key.kind() else {
                continue;
            };
            let mut names: Vec<&str> = words.iter().map(|it| word(*key, it).0).collect();
            assert!(!names.contains(&"?"), "{key:?}: {names:?}");
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), words.len(), "{key:?}");
        }
    }

    #[test]
    fn most_titles_are_translated() {
        let titles: Vec<Pair> = lines()
            .map(|line| match line {
                Line::Setting { title, .. } | Line::Days { title } | Line::Link { title, .. } => {
                    *title
                }
            })
            .collect();
        let same = titles.iter().filter(|title| title.0 == title.1).count();
        assert!(same <= 1, "{same} titles are the same in both languages");
    }

    #[test]
    fn links_stay_within_the_options_of_outlook() {
        for line in lines() {
            if let Line::Link { path, .. } = line {
                assert!(
                    path.chars().all(|c| c.is_ascii_alphanumeric() || c == '/'),
                    "{path}"
                );
            }
        }
    }
}

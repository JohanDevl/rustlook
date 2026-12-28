//! The texts of the interface, in English and French.
//!
//! Every text is a variant of [`Text`] with both translations side by side, so a missing
//! translation does not compile.

use std::sync::atomic::{AtomicU8, Ordering};

use rustlook_core::config::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The language for a setting: the given one, or the language of the OS when it is French.
pub fn resolve(setting: Language, system_locale: Option<&str>) -> Lang {
    match setting {
        Language::En => Lang::En,
        Language::Fr => Lang::Fr,
        Language::Auto => match system_locale {
            Some(locale) if locale.to_lowercase().starts_with("fr") => Lang::Fr,
            _ => Lang::En,
        },
    }
}

pub fn set_language(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
    // The widgets have a few texts of their own.
    gpui_kit::component::set_locale(match lang {
        Lang::En => "en",
        Lang::Fr => "fr",
    });
}

pub fn language() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::Fr,
        _ => Lang::En,
    }
}

macro_rules! texts {
    ($($name:ident: $en:literal, $fr:literal;)*) => {
        /// A text of the interface.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Text {
            $($name,)*
        }

        impl Text {
            pub const ALL: &'static [Text] = &[$(Text::$name,)*];

            pub fn in_language(self, lang: Lang) -> &'static str {
                match (self, lang) {
                    $((Text::$name, Lang::En) => $en,
                      (Text::$name, Lang::Fr) => $fr,)*
                }
            }
        }
    };
}

texts! {
    // Folders
    Inbox: "Inbox", "Boîte de réception";
    Drafts: "Drafts", "Brouillons";
    SentItems: "Sent Items", "Éléments envoyés";
    DeletedItems: "Deleted Items", "Éléments supprimés";
    JunkEmail: "Junk Email", "Courrier indésirable";
    Archive: "Archive", "Archive";
    Folders: "Folders", "Dossiers";

    // Date groups
    Today: "Today", "Aujourd'hui";
    Yesterday: "Yesterday", "Hier";
    ThisWeek: "This week", "Cette semaine";
    LastWeek: "Last week", "La semaine dernière";
    ThisMonth: "This month", "Ce mois-ci";
    Older: "Older", "Plus ancien";
    NoDate: "No date", "Sans date";

    // Message list and reader
    NoMessages: "No messages", "Aucun message";
    NoSubject: "(no subject)", "(sans objet)";
    SelectAMessage: "Select a message to read it", "Sélectionnez un message pour le lire";
    Loading: "Loading…", "Chargement…";
    From: "From", "De";
    To: "To", "À";
    Cc: "Cc", "Cc";
    Me: "me", "moi";
    CopyAddress: "Copy address", "Copier l'adresse";
    MorePeople: "more", "de plus";
    PersonLoading: "Looking for the details…", "Recherche des informations…";
    PersonFailed: "The details could not be loaded.", "Les informations n'ont pas pu être chargées.";
    JobTitle: "Job title", "Fonction";
    Department: "Department", "Service";
    Company: "Company", "Société";
    Manager: "Manager", "Responsable";
    Assistant: "Assistant", "Assistant ou assistante";
    Office: "Office", "Bureau";
    WorkPhone: "Work phone", "Tél. professionnel";
    MobilePhone: "Mobile phone", "Tél. mobile";
    HomePhone: "Home phone", "Tél. personnel";
    OtherPhone: "Other phone", "Autre téléphone";
    Fax: "Fax", "Télécopie";
    OtherEmail: "Other address", "Autre adresse";
    Chat: "Chat", "Messagerie instantanée";
    WorkAddress: "Work address", "Adresse professionnelle";
    HomeAddress: "Home address", "Adresse personnelle";
    PostalAddress: "Postal address", "Adresse postale";
    Website: "Website", "Site web";
    Attachments: "Attachments", "Pièces jointes";
    RemoteImagesBlocked: "Remote pictures are blocked to protect your privacy.", "Les images distantes sont bloquées pour protéger votre vie privée.";
    ShowImages: "Show pictures", "Afficher les images";
    AlwaysShowFrom: "Always show from this sender", "Toujours afficher pour cet expéditeur";
    AcceptMeeting: "Accept the invitation", "Accepter l'invitation";
    TentativeMeeting: "Accept the invitation tentatively", "Accepter provisoirement l'invitation";
    DeclineMeeting: "Decline the invitation", "Refuser l'invitation";
    FollowMeeting: "Follow the meeting without attending", "Suivre la réunion sans y participer";
    ProposeTime: "Propose another time", "Proposer une autre heure";
    RemoveMeeting: "Remove from calendar", "Retirer du calendrier";
    JoinMeeting: "Join the meeting", "Rejoindre la réunion";
    OpenInOutlook: "Open in Outlook on the web", "Ouvrir dans Outlook sur le web";
    BodyUnavailable: "The message could not be loaded.", "Le message n'a pas pu être chargé.";
    Retry: "Retry", "Réessayer";
    Draft: "Draft", "Brouillon";

    OpenAttachment: "Open an attachment", "Ouvrir une pièce jointe";
    ToggleConversations: "Group by conversation, or not", "Grouper par conversation, ou non";
    OlderInConversation: "Previous message of the conversation", "Message précédent de la conversation";
    NewerInConversation: "Next message of the conversation", "Message suivant de la conversation";
    InConversation: "messages in this conversation", "messages dans cette conversation";
    AttachmentNotOpened: "This kind of file is not opened from Rustlook. It is shown in its folder.", "Ce type de fichier ne s'ouvre pas depuis Rustlook. Il est affiché dans son dossier.";
    AttachmentFailed: "The attachment could not be downloaded", "La pièce jointe n'a pas pu être téléchargée";
    NoAttachment: "This message has no attachment", "Ce message n'a pas de pièce jointe";

    // Command bar
    NewMail: "New mail", "Nouveau courrier";
    Delete: "Delete", "Supprimer";
    ArchiveShort: "Archive", "Archiver";
    MoveTo: "Move to", "Déplacer vers";
    ReadUnread: "Read / Unread", "Lu / Non lu";
    Flag: "Flag", "Suivi";
    Sync: "Sync", "Synchroniser";
    SearchPlaceholder: "Search", "Rechercher";

    // Status bar
    Demo: "Demo mailbox", "Boîte de démonstration";
    Synced: "Up to date", "À jour";
    Syncing: "Syncing…", "Synchronisation…";
    Offline: "Offline", "Hors ligne";
    SignInRequired: "Sign-in required", "Connexion requise";
    SigningIn: "Sign in in the browser window…", "Connectez-vous dans la fenêtre du navigateur…";
    Connecting: "Connecting to Outlook…", "Connexion à Outlook…";
    ReadOnly: "Read-only", "Lecture seule";
    ReadOnlyNotice: "Rustlook may not change this in your mailbox yet. See [mailbox] writes in the settings.", "Rustlook ne peut pas encore modifier cela dans votre boîte. Voir [mailbox] writes dans les réglages.";
    SignIn: "Sign in", "Se connecter";
    SignInTitle: "Sign in to Microsoft 365", "Connectez-vous à Microsoft 365";
    SignInHelp: "Rustlook opens Outlook on the web in a browser window of its own. Your password and your session stay in that browser: Rustlook never sees them.", "Rustlook ouvre Outlook sur le web dans une fenêtre de navigateur qui lui est propre. Votre mot de passe et votre session restent dans ce navigateur : Rustlook ne les voit jamais.";
    SyncFailed: "Sync failed", "Échec de la synchronisation";
    PendingActions: "waiting to be sent", "en attente d'envoi";
    Unread: "unread", "non lus";

    // Writing
    NewMessage: "New message", "Nouveau message";
    ReplyTitle: "Reply", "Réponse";
    ForwardTitle: "Forward", "Transfert";
    Bcc: "Bcc", "Cci";
    Subject: "Subject", "Objet";
    Sent: "Sent", "Envoyé";
    ForwardedMessage: "Forwarded message", "Message transféré";
    WriteHere: "Write your message. Markdown works: **bold**, *italic*, - list, [link](https://…)", "Écrivez votre message. Le Markdown fonctionne : **gras**, *italique*, - liste, [lien](https://…)";
    Send: "Send", "Envoyer";
    SendMessage: "Send the message", "Envoyer le message";
    Attach: "Attach files", "Joindre des fichiers";
    RemoveAttachment: "Remove the last attachment", "Retirer la dernière pièce jointe";
    Discard: "Discard", "Supprimer";
    DiscardDraft: "Discard the draft", "Supprimer le brouillon";
    DraftEdited: "Not saved yet", "Pas encore enregistré";
    DraftSaving: "Saving…", "Enregistrement…";
    DraftSaved: "Draft saved", "Brouillon enregistré";
    NotSavedYet: "The draft could not be saved. Close again to lose the changes.", "Le brouillon n'a pas pu être enregistré. Fermer à nouveau abandonne les modifications.";
    DraftNotSaved: "Not saved", "Non enregistré";
    Sending: "Sending…", "Envoi…";
    MessageSent: "Message sent", "Message envoyé";
    ConfirmSendTitle: "Send this message?", "Envoyer ce message ?";
    ConfirmSendTo: "It will be sent to", "Il sera envoyé à";
    Cancel: "Cancel", "Annuler";
    NoRecipient: "Add at least one recipient.", "Ajoutez au moins un destinataire.";
    InvalidAddress: "is not an address", "n'est pas une adresse";
    FilesLeftOut: "The files of the original message are not in this forward. Attach them if they are needed.", "Les fichiers du message d'origine ne sont pas dans ce transfert. Joignez-les s'ils sont utiles.";
    NotSentYet: "Not sent yet. Send again to go on.", "Pas encore envoyé. Envoyez de nouveau pour continuer.";
    CarriedFile: "from the original message", "du message d'origine";
    AttachmentsTooLarge: "The attachments are too large", "Les pièces jointes sont trop volumineuses";
    AttachmentMissing: "This file can no longer be read", "Ce fichier n'est plus lisible";
    AttachmentUnreadable: "This file cannot be attached", "Ce fichier ne peut pas être joint";
    EmptySubjectWarning: "The subject is empty.", "L'objet est vide.";
    EmptyBodyWarning: "The message is empty.", "Le message est vide.";
    Limit: "limit", "limite";
    QuotedBelow: "The original message is quoted below your text.", "Le message d'origine est cité sous votre texte.";
    ComposeHintFields: "Tab / Shift+Tab: next or previous field", "Tab / Maj+Tab : champ suivant ou précédent";
    ComposeHintSend: "send", "envoyer";
    ComposeHintClose: "Esc: close and keep the draft", "Échap : fermer et garder le brouillon";
    OpenAMessageFirst: "Open a message first", "Ouvrez d'abord un message";

    // Commands
    CommandPalette: "Command palette", "Palette de commandes";
    TypeACommand: "Type a command or a folder…", "Tapez une commande ou un dossier…";
    NoResults: "No results", "Aucun résultat";
    NextMessage: "Next message", "Message suivant";
    PreviousMessage: "Previous message", "Message précédent";
    OpenMessage: "Open message", "Ouvrir le message";
    ArchiveMessage: "Archive", "Archiver";
    DeleteMessage: "Delete", "Supprimer";
    ToggleRead: "Mark as read or unread", "Marquer comme lu ou non lu";
    ToggleFlag: "Flag or unflag", "Activer ou retirer le suivi";
    MoveToFolder: "Move to folder…", "Déplacer vers un dossier…";
    Reply: "Reply", "Répondre";
    ReplyAll: "Reply all", "Répondre à tous";
    ReplyWithAgent: "Have an agent write a reply", "Faire écrire une réponse par un agent";
    AgentsTitle: "AI agents", "Agents IA";
    AgentsPort: "Port of the server", "Port du serveur";
    AgentsHelp: "What the AI agents of this computer may do with your mailboxes. Nothing until you allow it, and a right taken away is gone at once.", "Ce que les agents IA de cet ordinateur peuvent faire de vos boîtes. Rien sans votre accord, et un droit retiré l'est tout de suite.";
    Forward: "Forward", "Transférer";
    Compose: "New message", "Nouveau message";
    Search: "Search", "Rechercher";
    SearchMail: "Search mail (from:, subject:, is:unread…)", "Rechercher (from:, subject:, is:unread…)";
    GoToInbox: "Go to Inbox", "Aller à la boîte de réception";
    GoToSent: "Go to Sent Items", "Aller aux éléments envoyés";
    GoToDrafts: "Go to Drafts", "Aller aux brouillons";
    GoToFolder: "Go to folder", "Aller au dossier";
    Mailboxes: "Mailboxes", "Boîtes aux lettres";
    Mail: "Mail", "Courrier";
    Calendar: "Calendar", "Calendrier";
    Day: "Day", "Jour";
    WorkWeek: "Work week", "Semaine de travail";
    Week: "Week", "Semaine";
    GoToCalendar: "Go to the calendar", "Aller au calendrier";
    CalendarToday: "Calendar: today", "Calendrier : aujourd'hui";
    CalendarPrevious: "Calendar: earlier", "Calendrier : avant";
    CalendarNext: "Calendar: later", "Calendrier : après";
    CalendarDay: "Calendar: one day", "Calendrier : un jour";
    CalendarWorkWeek: "Calendar: work week", "Calendrier : semaine de travail";
    CalendarWeek: "Calendar: week", "Calendrier : semaine";
    NextMailbox: "Show the next mailbox", "Afficher la boîte suivante";
    AddMailbox: "Add a mailbox", "Ajouter une boîte";
    RemoveMailbox: "Remove this mailbox", "Retirer cette boîte";
    Refresh: "Sync now", "Synchroniser maintenant";
    FocusFolders: "Focus the folders", "Aller aux dossiers";
    FocusMessages: "Focus the message list", "Aller à la liste des messages";
    FocusReader: "Focus the reading pane", "Aller au panneau de lecture";
    ToggleTheme: "Switch between light and dark", "Basculer entre clair et sombre";
    DoNotDisturb: "Do not disturb: turn on or off", "Ne pas déranger : activer ou désactiver";
    Settings: "Settings", "Réglages";
    FilesNotYetNotice: "Rustlook cannot send files through Outlook Web on this mailbox yet: remove them to send the message, or keep it as a draft. See [mailbox] writes in the settings.", "Rustlook ne peut pas encore envoyer de fichiers par Outlook Web sur cette boîte : retirez-les pour envoyer le message, ou gardez-le en brouillon. Voir [mailbox] writes dans les réglages.";
    SettingsShared: "Shared with Outlook on the web: a change here is a change there. Nothing is changed before you save.", "Partagés avec Outlook sur le web : les modifier ici les modifie là-bas. Rien ne change avant l'enregistrement.";
    SettingsClosed: "Shown as Outlook has them. Rustlook may not change them in this mailbox: change them in Outlook on the web.", "Affichés tels qu'Outlook les a. Rustlook ne peut pas les modifier dans cette boîte : modifiez-les dans Outlook sur le web.";
    SettingsLoading: "Reading the settings from Outlook…", "Lecture des réglages depuis Outlook…";
    SettingsNotRead: "Outlook did not give these settings", "Outlook n'a pas donné ces réglages";
    SettingsWebOnly: "Only acts in Outlook on the web.", "N'agit que dans Outlook sur le web.";
    SettingsOpenOutlook: "Open in Outlook", "Ouvrir dans Outlook";
    SettingsAlsoInOutlook: "Also in Outlook on the web", "Aussi dans Outlook sur le web";
    SettingsLinksHelp: "These have an editor of their own, which opens in your browser.", "Ils ont leur propre éditeur, qui s'ouvre dans votre navigateur.";
    SettingsBadMoment: "Not a date and time, like 2026-12-24 18:00", "Pas une date et une heure, comme 2026-12-24 18:00";
    SettingsUnsaved: "Changes not saved", "Modifications non enregistrées";
    SettingsSave: "Save", "Enregistrer";
    SettingsSaving: "Saving the settings…", "Enregistrement des réglages…";
    SettingsKept: "Saved in Outlook", "Enregistré dans Outlook";
    SettingsNotKept: "Outlook kept its own value for", "Outlook a gardé sa valeur pour";
    SettingsNotSaved: "The settings could not be saved", "Les réglages n'ont pas pu être enregistrés";
    SettingsLeaveTitle: "Leave without saving?", "Quitter sans enregistrer ?";
    SettingsLeaveHelp: "The settings you changed go back to what Outlook has.", "Les réglages modifiés reviennent à ce qu'Outlook a.";
    SettingsLeave: "Leave", "Quitter";
    RepliesConfirmTitle: "Answer mail automatically?", "Répondre automatiquement aux mails ?";
    RepliesConfirmHelp: "Outlook will send your reply by itself to people who write to you.", "Outlook enverra de lui-même votre réponse aux personnes qui vous écrivent.";
    RepliesConfirm: "Turn on and save", "Activer et enregistrer";
    RemotePicturesTitle: "Pictures from the web", "Images du web";
    RemotePicturesHelp: "Loading a picture from the web tells its sender that you opened the mail, and from where. Pictures sent inside the mail always show; junk mail never loads any by itself.", "Charger une image du web dit à son expéditeur que vous avez ouvert le mail, et d'où. Les images envoyées dans le mail s'affichent toujours ; le courrier indésirable n'en charge jamais de lui-même.";
    RemotePicturesAlways: "Always, as Outlook does", "Toujours, comme Outlook";
    RemotePicturesOrganization: "From my organization only (recommended)", "Seulement de mon organisation (recommandé)";
    RemotePicturesAsk: "Ask each time", "Demander à chaque fois";
    RemotePicturesAskHelp: "Press i to show them in a message, Shift+I to always show those of its sender.", "Dans un message, i les affiche une fois, Maj+I toujours pour son expéditeur.";
    AppearanceTitle: "Appearance", "Apparence";
    ThemeTitle: "Theme", "Thème";
    ThemeSystem: "Like the system", "Comme le système";
    ThemeLight: "Light", "Clair";
    ThemeDark: "Dark", "Sombre";
    ListTitle: "Message list", "Liste des messages";
    WindowTitle: "Window", "Fenêtre";
    CloseToTray: "Keep Rustlook running when the window is closed", "Laisser Rustlook actif quand la fenêtre est fermée";
    CloseToTrayHelp: "New mail is still checked for. The Rustlook icon of the menu bar or of the notification area brings the window back, and quits.", "Le courrier est toujours relevé. L'icône de Rustlook, dans la barre des menus ou la zone de notification, rouvre la fenêtre et permet de quitter.";
    NoTrayHelp: "This desktop shows no icon for Rustlook: closing the window quits.", "Ce bureau n'affiche pas d'icône pour Rustlook : fermer la fenêtre quitte l'application.";
    GroupConversations: "Group messages by conversation", "Grouper les messages par conversation";
    OpenRustlook: "Open Rustlook", "Ouvrir Rustlook";
    PreferencesTitle: "Rustlook", "Rustlook";
    PreferencesHelp: "Only in Rustlook, on this computer. Kept in config.toml, and applied at once unless said otherwise.", "Seulement dans Rustlook, sur cet ordinateur. Gardés dans config.toml, et appliqués tout de suite sauf mention contraire.";
    PreferencesFile: "Show config.toml", "Afficher config.toml";
    FromNextStart: "From the next start.", "Au prochain démarrage.";
    LanguageTitle: "Language", "Langue";
    LanguageEnglish: "English", "Anglais (English)";
    LanguageFrench: "French (Français)", "Français";
    LanguageAuto: "Like the system", "Comme le système";
    FontSizeTitle: "Size of the text", "Taille du texte";
    AlertsTitle: "New mail alerts", "Alertes de nouveau courrier";
    AlertsHelp: "How Rustlook tells you about new mail in the inbox, even with its window closed.", "Comment Rustlook vous signale un nouveau message dans la boîte de réception, même fenêtre fermée.";
    AlertsEnabled: "Show a notification for new mail", "Afficher une notification pour un nouveau message";
    AlertsEnabledHelp: "With its sender, its subject and its first words. None while the inbox is in front of you.", "Avec son expéditeur, son objet et ses premiers mots. Aucune quand la boîte de réception est sous vos yeux.";
    AlertsSound: "Play a sound with it", "Jouer un son avec elle";
    AlertsSoundHelp: "Also when your system is set to not disturb: Rustlook cannot tell.", "Même quand votre système est réglé sur Ne pas déranger : Rustlook ne peut pas le savoir.";
    AlertsQuiet: "Do not disturb", "Ne pas déranger";
    AlertsQuietHelp: "Neither notification nor sound until you turn this off. Also in the command palette.", "Ni notification ni son tant que ce réglage est activé. Aussi dans la palette de commandes.";
    AlertsBadge: "Show the number of unread messages on the icon", "Afficher le nombre de messages non lus sur l'icône";
    AlertsBadgeHelp: "A number in the Dock of a Mac. A dot on the icon of the menu bar or of the notification area, with the number when you point at it.", "Un nombre dans le Dock d'un Mac. Un point sur l'icône de la barre des menus ou de la zone de notification, avec le nombre quand vous la survolez.";
    ReadingTitle: "Reading", "Lecture";
    MailViewTitle: "Drawing of the messages", "Affichage des messages";
    MailViewWeb: "As the sender made them", "Tels que l'expéditeur les a faits";
    MailViewNative: "Simplified, by Rustlook", "Simplifié, par Rustlook";
    TrustedTitle: "Always show the pictures of", "Toujours afficher les images de";
    TrustedHelp: "One address per line, or @domain for everybody there", "Une adresse par ligne, ou @domaine pour tous ses expéditeurs";
    WritesTitle: "What Rustlook may do", "Ce que Rustlook peut faire";
    WritesHelp: "Changes Rustlook may make in your mailbox. Taking a right away applies at once.", "Les changements que Rustlook peut faire dans votre boîte. Retirer un droit s'applique tout de suite.";
    WritesUntried: "Rustlook still refuses this on a real mailbox: it was not tried there yet.", "Rustlook le refuse encore sur une vraie boîte : cela n'y a pas encore été essayé.";
    WriteMarks: "Mark as read, flag", "Marquer comme lu, assurer le suivi";
    WriteMoves: "Move, archive and delete", "Déplacer, archiver et supprimer";
    WriteDrafts: "Save drafts", "Enregistrer des brouillons";
    WriteSend: "Send mail, after a confirmation", "Envoyer des mails, après confirmation";
    WriteAttachments: "Send files", "Envoyer des fichiers";
    WriteSettings: "Change the settings of Outlook", "Modifier les réglages d'Outlook";
    WriteReplies: "Change the automatic replies", "Modifier les réponses automatiques";
    WriteMeetings: "Answer invitations, after a confirmation", "Répondre aux invitations, après confirmation";
    SyncTitle: "Synchronization", "Synchronisation";
    PollFocused: "Seconds between two checks, in front", "Secondes entre deux vérifications, au premier plan";
    PollBackground: "Seconds between two checks, in the background", "Secondes entre deux vérifications, en arrière-plan";
    FirstInbox: "Messages fetched from the inbox the first time", "Messages de la boîte de réception lus la première fois";
    FirstFolders: "Messages fetched from each other folder the first time", "Messages de chaque autre dossier lus la première fois";
    KeepBodies: "Months the text of messages is kept", "Mois de conservation du texte des messages";
    KeepBodiesHelp: "On this computer only. 0 keeps it forever.", "Sur cet ordinateur seulement. 0 le garde toujours.";
    BrowserTitle: "Connection", "Connexion";
    BrowserHelp: "Rustlook gets your mail from Outlook on the web, which it opens out of sight in a browser of this computer. It runs apart from yours: your tabs, history and passwords are not touched.", "Rustlook récupère vos mails depuis Outlook sur le web, qu'il ouvre de façon invisible dans un navigateur de cet ordinateur. Il fonctionne à part du vôtre : vos onglets, votre historique et vos mots de passe ne sont pas touchés.";
    BrowserKind: "Browser used by Rustlook", "Navigateur utilisé par Rustlook";
    BrowserAuto: "Automatic", "Automatique";
    BrowserBuiltIn: "built into Windows", "intégré à Windows";
    BrowserNone: "none found", "aucun trouvé";
    BrowserOther: "Another Chromium browser…", "Un autre navigateur Chromium…";
    BrowserRestart: "To use a new choice, quit Rustlook and open it again. You may have to sign in again.", "Pour utiliser un nouveau choix, quittez Rustlook puis rouvrez-le. Vous devrez peut-être vous reconnecter.";
    BrowserStaysSignedIn: "If Rustlook asks you to sign in each time it starts, choose Edge or Chrome.", "Si Rustlook vous demande de vous connecter à chaque démarrage, choisissez Edge ou Chrome.";
    BrowserInstallOne: "Rustlook needs Chrome, Edge, Chromium or Brave: install one of them, or choose where yours is.", "Rustlook a besoin de Chrome, Edge, Chromium ou Brave : installez l'un d'eux, ou indiquez où se trouve le vôtre.";
    BrowserMissing: "This browser is no longer on this computer. Choose another one.", "Ce navigateur n'est plus sur cet ordinateur. Choisissez-en un autre.";
    BrowserNotAProgram: "What you chose is not an application Rustlook can open: it takes a browser based on Chromium, not Safari or Firefox. Nothing was changed.", "Ce que vous avez choisi n'est pas une application que Rustlook peut ouvrir : il lui faut un navigateur basé sur Chromium, pas Safari ni Firefox. Rien n'a changé.";
    KeysTitle: "Keys", "Touches";
    KeysHelp: "Type another key to replace the ones of a command, such as e, shift-i, g i or secondary-k (Command on a Mac, Control elsewhere).", "Tapez une autre touche pour remplacer celles d'une commande, comme e, shift-i, g i ou secondary-k (Commande sur Mac, Contrôle ailleurs).";
    KeysWrong: "Not a key", "Pas une touche";
    UpdatesTitle: "Updates", "Mises à jour";
    UpdateRustlook: "Look for an update, or install the one found", "Rechercher une mise à jour, ou installer celle trouvée";
    UpdatesHelp: "Rustlook asks GitHub for its latest version. Nothing is installed before you say so.", "Rustlook demande à GitHub sa dernière version. Rien n'est installé sans votre accord.";
    UpdatesNotHere: "This copy of Rustlook was built from source: it does not update itself.", "Cette copie de Rustlook a été compilée depuis les sources : elle ne se met pas à jour.";
    ChannelTitle: "Versions to offer", "Versions à proposer";
    ChannelStable: "Stable: the releases (recommended)", "Stable : les versions publiées (recommandé)";
    ChannelNightly: "Nightly: each change as soon as it is made, may be broken", "Nightly : chaque changement dès qu'il est fait, peut être cassé";
    ChannelHelp: "Rustlook never goes back to an older version: from nightly to stable, the change comes with the next release.", "Rustlook ne revient jamais à une version plus ancienne : de nightly à stable, le changement se fait à la prochaine version publiée.";
    UpdateCheckAutomatically: "Look for updates by itself", "Rechercher les mises à jour automatiquement";
    UpdateCheckNow: "Check now", "Vérifier maintenant";
    UpdateRunning: "Installed version:", "Version installée :";
    UpdateChecking: "Looking for an update…", "Recherche d'une mise à jour…";
    UpdateNone: "Rustlook is up to date", "Rustlook est à jour";
    UpdateAvailable: "A new version of Rustlook is available:", "Une nouvelle version de Rustlook est disponible :";
    UpdateTo: "Update to", "Passer à";
    UpdateDownload: "Download", "Télécharger";
    UpdateDownloading: "Downloading", "Téléchargement de";
    UpdateInstalling: "Installing", "Installation de";
    UpdateInstalled: "Restart Rustlook to finish the update to", "Redémarrez Rustlook pour finir le passage à";
    UpdateRestart: "Restart to update", "Redémarrer pour mettre à jour";
    UpdateCheckFailed: "Could not look for an update", "Recherche de mise à jour impossible";
    UpdateFailed: "The update could not be installed", "La mise à jour n'a pas pu être installée";
    UpdateNoticeAvailable: "Update available", "Mise à jour disponible";
    UpdateNoticeInstall: "Update", "Mettre à jour";
    UpdateNoticeInstalled: "Update ready", "Mise à jour prête";
    UpdateNoticeRestart: "Restart", "Redémarrer";
    UpdateCloseMessage: "Send or close the message you are writing first.", "Envoyez ou fermez d'abord le message en cours d'écriture.";
    Quit: "Quit Rustlook", "Quitter Rustlook";
    NotYet: "Not available yet", "Pas encore disponible";
    ActionFailed: "The server refused an action", "Le serveur a refusé une action";
    Dismiss: "Dismiss", "Ignorer";
    Results: "results", "résultats";
    OneResult: "result", "résultat";
    SearchingServer: "searching the whole mailbox…", "recherche dans toute la boîte…";
    FromServer: "from the server", "du serveur";
    ServerSearchFailed: "the server could not be searched", "recherche sur le serveur impossible";
    Messages: "Messages", "Messages";
    CloseSearch: "Close search", "Fermer la recherche";
}

/// A text that is used in one place only, in English and in French. The settings have many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair(pub &'static str, pub &'static str);

impl Pair {
    pub fn in_language(self, lang: Lang) -> &'static str {
        match lang {
            Lang::En => self.0,
            Lang::Fr => self.1,
        }
    }

    /// The text in the current language.
    pub fn t(self) -> &'static str {
        self.in_language(language())
    }
}

/// The text in the current language.
pub fn t(text: Text) -> &'static str {
    text.in_language(language())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_both_translations() {
        for text in Text::ALL {
            assert!(!text.in_language(Lang::En).trim().is_empty(), "{text:?}");
            assert!(!text.in_language(Lang::Fr).trim().is_empty(), "{text:?}");
        }
    }

    #[test]
    fn most_texts_differ_between_the_languages() {
        let same = Text::ALL
            .iter()
            .filter(|text| text.in_language(Lang::En) == text.in_language(Lang::Fr))
            .count();
        assert!(
            same <= 4,
            "{same} texts are identical: translations missing?"
        );
    }

    #[test]
    fn the_language_follows_the_setting_then_the_system() {
        assert_eq!(resolve(Language::Fr, Some("en-US")), Lang::Fr);
        assert_eq!(resolve(Language::En, Some("fr-FR")), Lang::En);
        assert_eq!(resolve(Language::Auto, Some("fr-BE")), Lang::Fr);
        assert_eq!(resolve(Language::Auto, Some("FR")), Lang::Fr);
        assert_eq!(resolve(Language::Auto, Some("de-DE")), Lang::En);
        assert_eq!(resolve(Language::Auto, None), Lang::En);
    }

    #[test]
    fn a_pair_has_its_two_languages() {
        let pair = Pair("Save", "Enregistrer");
        assert_eq!(pair.in_language(Lang::En), "Save");
        assert_eq!(pair.in_language(Lang::Fr), "Enregistrer");
    }
}

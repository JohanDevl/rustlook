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
    Attachments: "Attachments", "Pièces jointes";
    RemoteImagesBlocked: "Remote pictures are blocked to protect your privacy.", "Les images distantes sont bloquées pour protéger votre vie privée.";
    ShowImages: "Show pictures", "Afficher les images";
    AlwaysShowFrom: "Always show from this sender", "Toujours afficher pour cet expéditeur";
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
    DraftNotSaved: "Not saved", "Non enregistré";
    Sending: "Sending…", "Envoi…";
    MessageSent: "Message sent", "Message envoyé";
    ConfirmSendTitle: "Send this message?", "Envoyer ce message ?";
    ConfirmSendTo: "It will be sent to", "Il sera envoyé à";
    Cancel: "Cancel", "Annuler";
    NoRecipient: "Add at least one recipient.", "Ajoutez au moins un destinataire.";
    InvalidAddress: "is not an address", "n'est pas une adresse";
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
    Forward: "Forward", "Transférer";
    Compose: "New message", "Nouveau message";
    Search: "Search", "Rechercher";
    SearchMail: "Search mail (from:, subject:, is:unread…)", "Rechercher (from:, subject:, is:unread…)";
    GoToInbox: "Go to Inbox", "Aller à la boîte de réception";
    GoToSent: "Go to Sent Items", "Aller aux éléments envoyés";
    GoToDrafts: "Go to Drafts", "Aller aux brouillons";
    GoToFolder: "Go to folder", "Aller au dossier";
    Refresh: "Sync now", "Synchroniser maintenant";
    FocusFolders: "Focus the folders", "Aller aux dossiers";
    FocusMessages: "Focus the message list", "Aller à la liste des messages";
    FocusReader: "Focus the reading pane", "Aller au panneau de lecture";
    ToggleTheme: "Switch between light and dark", "Basculer entre clair et sombre";
    Settings: "Settings", "Réglages";
    FilesNotYetNotice: "Rustlook cannot send files through Outlook Web on this mailbox yet: remove them to send the message, or keep it as a draft. See [mailbox] writes in the settings.", "Rustlook ne peut pas encore envoyer de fichiers par Outlook Web sur cette boîte : retirez-les pour envoyer le message, ou gardez-le en brouillon. Voir [mailbox] writes dans les réglages.";
    SettingsSaved: "Saved in config.toml, applied at once.", "Enregistré dans config.toml, appliqué tout de suite.";
    RemotePicturesTitle: "Pictures from the web", "Images du web";
    RemotePicturesHelp: "Loading a picture from the web tells its sender that you opened the mail, and from where. Pictures sent inside the mail always show; junk mail never loads any by itself.", "Charger une image du web dit à son expéditeur que vous avez ouvert le mail, et d'où. Les images envoyées dans le mail s'affichent toujours ; le courrier indésirable n'en charge jamais de lui-même.";
    RemotePicturesAlways: "Always, as Outlook does", "Toujours, comme Outlook";
    RemotePicturesOrganization: "From my organization only (recommended)", "Seulement de mon organisation (recommandé)";
    RemotePicturesAsk: "Ask each time", "Demander à chaque fois";
    RemotePicturesAskHelp: "Press i to show them in a message, Shift+I to always show those of its sender.", "i les affiche dans un message, Maj+I toujours pour son expéditeur.";
    AppearanceTitle: "Appearance", "Apparence";
    ThemeSystem: "Like the system", "Comme le système";
    ThemeLight: "Light", "Clair";
    ThemeDark: "Dark", "Sombre";
    ListTitle: "Message list", "Liste des messages";
    GroupConversations: "Group messages by conversation", "Grouper les messages par conversation";
    UpdatesTitle: "Updates", "Mises à jour";
    UpdateRustlook: "Look for an update, or install the one found", "Rechercher une mise à jour, ou installer celle trouvée";
    UpdatesHelp: "Rustlook asks GitHub for its latest version. Nothing is installed before you say so.", "Rustlook demande à GitHub sa dernière version. Rien n'est installé sans votre accord.";
    UpdatesNotHere: "This copy of Rustlook was built from source: it does not update itself.", "Cette copie de Rustlook a été compilée depuis les sources : elle ne se met pas à jour.";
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
}

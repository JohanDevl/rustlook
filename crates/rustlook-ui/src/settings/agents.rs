//! What AI agents may do with the mailboxes, and the setup of those of this computer.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Entity, ParentElement as _, Styled as _, div};
use rustlook_core::config::Mcp;
use rustlook_core::paths::FIRST_MAILBOX;
use rustlook_core::source::WriteKind;
use rustlook_mcp::install::{Client, Setup, snippet};

use super::preferences::{number, on_page, page};
use crate::i18n::{Pair, Text};
use crate::mailboxes::Mailboxes;
use crate::state::{AppState, ServerStatus};
use crate::workspace::folder_name;

const NOT_HERE: Pair = Pair(
    "The demo does not work with agents.",
    "La démo ne travaille pas avec les agents.",
);
const ENABLED: Pair = Pair(
    "Let AI agents reach your mailboxes",
    "Laisser les agents IA accéder à vos boîtes",
);
const ENABLED_HELP: Pair = Pair(
    "Rustlook runs an MCP server for the programs of this computer that have its token.",
    "Rustlook héberge un serveur MCP pour les programmes de cet ordinateur qui ont son jeton.",
);
const STARTING: Pair = Pair("The server is starting…", "Le serveur démarre…");
const RUNNING: Pair = Pair("The server runs at", "Le serveur répond à");
const PORT_IN_USE: Pair = Pair(
    "Another program uses this port: pick another one.",
    "Un autre programme utilise ce port : choisissez-en un autre.",
);
const NOT_STARTED: Pair = Pair("The server did not start", "Le serveur n'a pas démarré");
const MAILBOXES_TITLE: Pair = Pair(
    "Which mailboxes agents reach",
    "Les boîtes accessibles aux agents",
);
const MAILBOXES_HELP: Pair = Pair(
    "The others do not exist for them. What agents may read and change below holds for each of these.",
    "Les autres n'existent pas pour eux. Ce que les agents peuvent lire et changer, plus bas, vaut pour chacune de celles-ci.",
);
const ALL_MAILBOXES: Pair = Pair(
    "All mailboxes, later ones included",
    "Toutes les boîtes, même futures",
);
const FOLDERS_OF: Pair = Pair("Folders of", "Dossiers de");
const READ_TITLE: Pair = Pair("What agents may read", "Ce que les agents peuvent lire");
const READ_HELP: Pair = Pair(
    "An agent sends what it reads to its provider. The other folders do not exist for it.",
    "Un agent envoie ce qu'il lit à son fournisseur. Les autres dossiers n'existent pas pour lui.",
);
const ALL_FOLDERS: Pair = Pair(
    "All folders, later ones included",
    "Tous les dossiers, même futurs",
);
const CHANGE_TITLE: Pair = Pair(
    "What agents may change",
    "Ce que les agents peuvent changer",
);
const CHANGE_HELP: Pair = Pair(
    "Each right is separate. With them, an agent acts without asking you here: a message it reads could trick it into doing so.",
    "Chaque droit est séparé. Avec eux, un agent agit sans vous demander ici : un message qu'il lit pourrait l'y pousser par ruse.",
);
const NOT_RUSTLOOK: Pair = Pair(
    "Rustlook itself may not do this yet: see “What Rustlook may do”.",
    "Rustlook lui-même n'en a pas encore le droit : voir « Ce que Rustlook peut faire ».",
);
const CLIENTS_TITLE: Pair = Pair("Agents of this computer", "Agents de cet ordinateur");
const CLIENTS_HELP: Pair = Pair(
    "Adds the server to the settings of the agent, and keeps a copy of them as they were.",
    "Ajoute le serveur aux réglages de l'agent, et garde une copie de ces réglages d'origine.",
);
const TURN_ON_FIRST: Pair = Pair("Turn the access on first.", "Activez d'abord l'accès.");
const NO_PROGRAM: Pair = Pair("Not on this computer", "Absent de cet ordinateur");
const MISSING: Pair = Pair("Not set up", "Non configuré");
const OUTDATED: Pair = Pair(
    "Set up with an old address or token",
    "Configuré avec une ancienne adresse ou un ancien jeton",
);
const DONE: Pair = Pair("Set up", "Configuré");
const INSTALL: Pair = Pair("Set up", "Configurer");
const UPDATE: Pair = Pair("Update", "Mettre à jour");
const REMOVE: Pair = Pair("Remove", "Retirer");
const OTHERS: Pair = Pair("Other agents", "Autres agents");
const OTHERS_HELP: Pair = Pair(
    "The configuration holds the token: whoever has it on this computer reaches the mailboxes.",
    "La configuration contient le jeton : qui l'a sur cet ordinateur accède aux boîtes.",
);
const COPY: Pair = Pair("Copy the configuration", "Copier la configuration");
const TOKEN: Pair = Pair("Token", "Jeton");
const TOKEN_HELP: Pair = Pair(
    "A new one locks out every agent set up so far.",
    "Un nouveau bloque tous les agents déjà configurés.",
);
const NEW_TOKEN: Pair = Pair("New token", "Nouveau jeton");

/// A right agents may be given: its title, what it means, where it is kept, and the right
/// Rustlook itself needs for it.
struct Right {
    title: Pair,
    help: Pair,
    of: fn(&mut Mcp) -> &mut bool,
    kind: WriteKind,
}

const RIGHTS: [Right; 4] = [
    Right {
        title: Pair("Save drafts", "Enregistrer des brouillons"),
        help: Pair(
            "They stay in the Drafts folder until someone sends them.",
            "Ils restent dans les brouillons tant que personne ne les envoie.",
        ),
        of: |mcp| &mut mcp.drafts,
        kind: WriteKind::Drafts,
    },
    Right {
        title: Pair("Send mail", "Envoyer des mails"),
        help: Pair(
            "In your name, to anyone, without your confirmation, and for good. Only the drafts agents saved themselves.",
            "En votre nom, à n'importe qui, sans confirmation et sans retour. Seulement les brouillons enregistrés par les agents.",
        ),
        of: |mcp| &mut mcp.send,
        kind: WriteKind::Send,
    },
    Right {
        title: Pair("Move messages", "Déplacer des messages"),
        help: Pair(
            "Between the folders they may read, archive included.",
            "Entre les dossiers qu'ils peuvent lire, archive comprise.",
        ),
        of: |mcp| &mut mcp.moves,
        kind: WriteKind::Moves,
    },
    Right {
        title: Pair("Delete messages", "Supprimer des messages"),
        help: Pair(
            "To the deleted items, never for good.",
            "Vers les éléments supprimés, jamais définitivement.",
        ),
        of: |mcp| &mut mcp.deletes,
        kind: WriteKind::Moves,
    },
];

/// A switch on something in the access of agents.
fn switch(
    title: impl Into<gpui_kit::SharedString>,
    state: &Entity<AppState>,
    read: impl Fn(&Mcp) -> bool + 'static,
    write: impl Fn(&mut Mcp, bool) + 'static,
) -> SettingItem {
    let (reader, writer) = (state.clone(), state.clone());
    SettingItem::new(
        title,
        SettingField::switch(
            move |cx| read(&reader.read(cx).config().mcp),
            move |on, cx| {
                writer.update(cx, |state, cx| {
                    state.change_agent_access(|mcp| write(mcp, on), cx);
                });
            },
        ),
    )
}

pub fn agents(mailboxes: &Entity<Mailboxes>, cx: &App) -> SettingPage {
    let mailboxes = mailboxes.read(cx);
    // It runs the server. The settings are the same in all of them.
    let state = mailboxes.first();
    let base = page(Text::AgentsTitle, Text::AgentsHelp, IconName::Bot);
    if !state.read(cx).has_agents() {
        let nothing = SettingItem::render(|_, _, cx| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(NOT_HERE.t())
        });
        return base.group(SettingGroup::new().items(on_page(Text::AgentsTitle, [nothing])));
    }
    let access = &state.read(cx).config().mcp;
    let group = |title: Pair, help: Pair, items: Vec<SettingItem>| {
        SettingGroup::new()
            .title(title.t())
            .description(help.t())
            .items(on_page(Text::AgentsTitle, items))
    };
    let base = base.group(SettingGroup::new().items(on_page(Text::AgentsTitle, server(state, cx))));
    // With a single mailbox that agents reach, there is nothing to choose.
    let base = if mailboxes.several() || !reaches(access, FIRST_MAILBOX) {
        base.group(group(
            MAILBOXES_TITLE,
            MAILBOXES_HELP,
            reached(mailboxes, state, cx),
        ))
    } else {
        base
    };
    let everything = switch(
        ALL_FOLDERS.t(),
        state,
        |mcp| mcp.all_folders,
        |mcp, on| mcp.all_folders = on,
    );
    let mut base = if access.all_folders || mailboxes.several() {
        base.group(group(READ_TITLE, READ_HELP, vec![everything]))
    } else {
        let mut items = vec![everything];
        items.extend(folders(state, state, cx));
        base.group(group(READ_TITLE, READ_HELP, items))
    };
    if !access.all_folders && mailboxes.several() {
        for (number, mailbox) in mailboxes.numbered() {
            if let Some(address) = address(mailbox, cx).filter(|_| reaches(access, number)) {
                base = base.group(
                    SettingGroup::new()
                        .title(format!("{} {address}", FOLDERS_OF.t()))
                        .items(on_page(Text::AgentsTitle, folders(mailbox, state, cx))),
                );
            }
        }
    }
    base.group(group(CHANGE_TITLE, CHANGE_HELP, rights(state, cx)))
        .group(group(CLIENTS_TITLE, CLIENTS_HELP, clients(state, cx)))
        .group(group(OTHERS, OTHERS_HELP, others(state, cx)))
}

fn server(state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let status = match state.read(cx).server_status() {
        ServerStatus::Off => ENABLED_HELP.t().to_owned(),
        ServerStatus::Starting => STARTING.t().to_owned(),
        ServerStatus::Running(endpoint) => format!("{} {}", RUNNING.t(), endpoint.url),
        ServerStatus::PortInUse(_) => PORT_IN_USE.t().to_owned(),
        ServerStatus::Failed(reason) => format!("{}: {reason}", NOT_STARTED.t()),
    };
    let (reader, writer) = (state.clone(), state.clone());
    vec![
        switch(
            ENABLED.t(),
            state,
            |mcp| mcp.enabled,
            |mcp, on| mcp.enabled = on,
        )
        .description(status),
        number(
            Text::AgentsPort,
            1024..=65_535,
            1,
            move |cx| f64::from(reader.read(cx).config().mcp.port),
            move |port, cx| {
                writer.update(cx, |state, cx| {
                    state.change_agent_access(|mcp| mcp.port = port as u16, cx);
                });
            },
        ),
    ]
}

/// Whether the user picked this mailbox for agents, the server running or not.
fn reaches(access: &Mcp, number: u32) -> bool {
    access.all_mailboxes || access.mailboxes.contains(&number)
}

/// The address of a mailbox somebody has signed in to.
fn address(mailbox: &Entity<AppState>, cx: &App) -> Option<String> {
    let account = mailbox.read(cx).account.as_ref();
    account.map(|account| account.address.clone())
}

/// The mailboxes agents may reach: all of them, or those picked one by one.
fn reached(mailboxes: &Mailboxes, state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let mut items = vec![switch(
        ALL_MAILBOXES.t(),
        state,
        |mcp| mcp.all_mailboxes,
        |mcp, on| mcp.all_mailboxes = on,
    )];
    if !state.read(cx).config().mcp.all_mailboxes {
        items.extend(mailboxes.numbered().filter_map(|(number, mailbox)| {
            Some(switch(
                address(mailbox, cx)?,
                state,
                move |mcp| mcp.mailboxes.contains(&number),
                move |mcp, on| mcp.allow_mailbox(number, on),
            ))
        }));
    }
    items
}

/// The folders of `mailbox`, each with its switch in the settings `state` keeps.
fn folders(mailbox: &Entity<AppState>, state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let folders = &mailbox.read(cx).folders;
    folders
        .iter()
        .map(|folder| {
            let (read, written) = (folder.remote_id.clone(), folder.remote_id.clone());
            switch(
                folder_name(folder),
                state,
                move |mcp| mcp.folders.contains(&read),
                move |mcp, on| mcp.allow_folder(&written, on),
            )
        })
        .collect()
}

fn rights(state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let app = state.read(cx);
    RIGHTS
        .iter()
        .map(|right| {
            let of = right.of;
            let help = if app.may(right.kind) {
                right.help.t().to_owned()
            } else {
                format!("{} {}", right.help.t(), NOT_RUSTLOOK.t())
            };
            switch(
                right.title.t(),
                state,
                move |mcp| *of(&mut mcp.clone()),
                move |mcp, on| *of(mcp) = on,
            )
            .description(help)
        })
        .collect()
}

fn clients(state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let app = state.read(cx);
    let running = matches!(app.server_status(), ServerStatus::Running(_));
    let mut items: Vec<SettingItem> = app
        .agent_clients()
        .iter()
        .map(|&(client, setup)| client_row(state, client, setup, running))
        .collect();
    if let Some(problem) = app.agent_client_problem() {
        let problem = problem.to_owned();
        items.push(SettingItem::render(move |_, _, cx| {
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem.clone())
        }));
    }
    items
}

fn client_row(
    state: &Entity<AppState>,
    client: Client,
    setup: Setup,
    running: bool,
) -> SettingItem {
    // Without the server there is no address to compare with, nor to write.
    let setup = match setup {
        Setup::Outdated if !running => Setup::Done,
        setup => setup,
    };
    let (status, action) = match setup {
        Setup::NoProgram => (NO_PROGRAM, None),
        Setup::Missing if !running => (TURN_ON_FIRST, None),
        Setup::Missing => (MISSING, Some(INSTALL)),
        Setup::Outdated => (OUTDATED, Some(UPDATE)),
        Setup::Done => (DONE, None),
    };
    let there = matches!(setup, Setup::Outdated | Setup::Done);
    let state = state.clone();
    SettingItem::new(
        client.name(),
        SettingField::render(move |_, _, _| {
            let (install, remove) = (state.clone(), state.clone());
            h_flex()
                .gap_2()
                .when_some(action, |row, action| {
                    row.child(
                        Button::new(("agent-install", client as usize))
                            .small()
                            .primary()
                            .label(action.t())
                            .on_click(move |_, _, cx| {
                                install.update(cx, |state, cx| state.install_client(client, cx));
                            }),
                    )
                })
                .when(there, |row| {
                    row.child(
                        Button::new(("agent-remove", client as usize))
                            .small()
                            .outline()
                            .label(REMOVE.t())
                            .on_click(move |_, _, cx| {
                                remove.update(cx, |state, cx| state.remove_client(client, cx));
                            }),
                    )
                })
        }),
    )
    .description(status.t())
}

fn others(state: &Entity<AppState>, cx: &App) -> Vec<SettingItem> {
    let ServerStatus::Running(endpoint) = state.read(cx).server_status() else {
        let first = SettingItem::render(|_, _, cx| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(TURN_ON_FIRST.t())
        });
        return vec![first];
    };
    let configuration = snippet(endpoint);
    let state = state.clone();
    vec![
        SettingItem::new(
            "MCP",
            SettingField::render(move |_, _, _| {
                Clipboard::new("agent-copy")
                    .small()
                    .label(COPY.t())
                    .value(configuration.clone())
            }),
        ),
        SettingItem::new(
            TOKEN.t(),
            SettingField::render(move |_, _, _| {
                let state = state.clone();
                Button::new("agent-token")
                    .small()
                    .outline()
                    .label(NEW_TOKEN.t())
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.renew_agent_token(cx));
                    })
            }),
        )
        .description(TOKEN_HELP.t()),
    ]
}

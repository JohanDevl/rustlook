//! The command palette: every command with its keys, the folders, and the latest messages.
//!
//! The same list, limited to folders, picks the destination of a move.

use std::rc::Rc;

use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex,
};
use gpui_kit::{
    AppContext as _, Context, ParentElement as _, SharedString, Styled as _, Window, div,
};

use rustlook_core::compose::format_size;

use crate::i18n::{Text, t};
use crate::keymap::{self, Command as KeyCommand};
use crate::mailboxes::Summary;
use crate::workspace::{Workspace, folder_icon, folder_name};

/// What an entry of the palette does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    Run(&'static str),
    OpenFolder(i64),
    MoveTo(i64),
    OpenMessage(i64),
    OpenAttachment(i64),
    /// The mailbox at this place in the list.
    ShowMailbox(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Commands, folders to go to, recent messages.
    Everything,
    /// Folders to move the selected message to.
    MoveTo,
    /// The files of the open message.
    Attachments,
}

struct Item {
    label: SharedString,
    hint: SharedString,
    icon: Option<gpui_kit::assets::IconName>,
    entry: Entry,
}

struct Group {
    heading: SharedString,
    items: Vec<Item>,
}

/// How many of the listed messages the palette offers.
const RECENT_MESSAGES: usize = 30;

fn groups(workspace: &Workspace, mode: Mode, cx: &Context<Workspace>) -> Vec<Group> {
    let state = workspace.state().read(cx);
    let mac = cfg!(target_os = "macos");
    let folder_items = |entry: fn(i64) -> Entry| -> Vec<Item> {
        state
            .folders
            .iter()
            .map(|folder| Item {
                label: folder_name(folder),
                hint: "".into(),
                icon: Some(folder_icon(folder.kind)),
                entry: entry(folder.id),
            })
            .collect()
    };
    if mode == Mode::MoveTo {
        return vec![Group {
            heading: t(Text::MoveToFolder).into(),
            items: folder_items(Entry::MoveTo),
        }];
    }
    if mode == Mode::Attachments {
        let files = state.opened.iter().flat_map(|opened| &opened.attachments);
        return vec![Group {
            heading: t(Text::Attachments).into(),
            items: files
                .filter(|file| !file.is_inline)
                .map(|file| Item {
                    label: file.name.clone().into(),
                    hint: format_size(file.size.max(0) as u64).into(),
                    icon: Some(gpui_kit::assets::IconName::Paperclip),
                    entry: Entry::OpenAttachment(file.id),
                })
                .collect(),
        }];
    }
    let (resolved, _) = keymap::resolve(&state.config().keys, mac);
    let commands = resolved
        .into_iter()
        .map(|(command, keys): (&'static KeyCommand, Vec<String>)| Item {
            label: t(command.title).into(),
            hint: keys
                .first()
                .map(|keys| keymap::display_keys(keys, mac))
                .unwrap_or_default()
                .into(),
            icon: None,
            entry: Entry::Run(command.id),
        })
        .collect();
    let messages = state
        .listed()
        .into_iter()
        .take(RECENT_MESSAGES)
        .map(|message| Item {
            label: format!("{} — {}", message.sender.label(), message.subject).into(),
            hint: "".into(),
            icon: Some(gpui_kit::assets::IconName::Mail),
            entry: Entry::OpenMessage(message.id),
        })
        .collect();
    let everything = [
        Group {
            heading: t(Text::CommandPalette).into(),
            items: commands,
        },
        Group {
            heading: t(Text::Mailboxes).into(),
            items: mailboxes(workspace, cx),
        },
        Group {
            heading: t(Text::GoToFolder).into(),
            items: folder_items(Entry::OpenFolder),
        },
        Group {
            heading: t(Text::Messages).into(),
            items: messages,
        },
    ];
    everything
        .into_iter()
        .filter(|group| !group.items.is_empty())
        .collect()
}

/// The mailboxes to show, when there are several.
fn mailboxes(workspace: &Workspace, cx: &Context<Workspace>) -> Vec<Item> {
    let mailboxes = workspace.mailboxes().read(cx);
    if !mailboxes.several() {
        return Vec::new();
    }
    mailboxes
        .states()
        .enumerate()
        .map(|(index, state)| {
            let summary = Summary::of(state.read(cx));
            Item {
                label: summary
                    .name
                    .unwrap_or_else(|| t(Text::SignInRequired).to_owned())
                    .into(),
                hint: summary.address.into(),
                icon: Some(gpui_kit::assets::IconName::Inbox),
                entry: Entry::ShowMailbox(index),
            }
        })
        .collect()
}

/// Opens the palette as a dialog over the window.
pub fn open(
    workspace: &mut Workspace,
    mode: Mode,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let groups = Rc::new(groups(workspace, mode, cx));
    let state = cx.new(|cx| CommandState::new(window, cx));
    let owner = cx.entity().downgrade();
    let placeholder = match mode {
        Mode::Everything => t(Text::TypeACommand),
        Mode::MoveTo => t(Text::MoveToFolder),
        Mode::Attachments => t(Text::OpenAttachment),
    };
    let focus_state = state.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let groups = groups.clone();
        let state = state.clone();
        let owner = owner.clone();
        dialog
            .close_button(false)
            .p_0()
            .content(move |content, _, _| {
                let mut command = Command::new(&state)
                    .large()
                    .bordered(false)
                    .placeholder(placeholder)
                    .empty(|_, _, cx| {
                        div()
                            .p_4()
                            .text_color(cx.theme().muted_foreground)
                            .child(t(Text::NoResults))
                    });
                for group in groups.iter() {
                    let mut built = CommandGroup::new().label(group.heading.clone());
                    for item in &group.items {
                        let (label, hint, icon) =
                            (item.label.clone(), item.hint.clone(), item.icon);
                        built = built.item(CommandItem::new().label(label.clone()).child(
                            move |_, cx| {
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .children(icon.map(|icon| Icon::new(icon).small()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(label.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(hint.clone()),
                                    )
                            },
                        ));
                    }
                    command = command.group(built);
                }
                let groups = groups.clone();
                let owner = owner.clone();
                content.child(command.on_confirm(move |index: IndexPath, window, cx| {
                    let entry = groups
                        .get(index.section)
                        .and_then(|group| group.items.get(index.row))
                        .map(|item| item.entry);
                    window.close_dialog(cx);
                    if let Some(entry) = entry {
                        _ = owner
                            .update(cx, |workspace, cx| workspace.run_entry(entry, window, cx));
                    }
                }))
            })
    });
    focus_state.update(cx, |state, cx| state.focus(window, cx));
}

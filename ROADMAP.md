# Roadmap

Where Rustlook stands next to Outlook for everyday mail, and what comes next. The layout
follows the roadmap of [rusty-teams](https://github.com/danieldaeschle/rusty-teams/blob/main/ROADMAP.md).
Milestones, decisions and open problems are in [PLAN.md](PLAN.md).

- **Done**: works in the app. Every request it makes was tried on a real mailbox.
- **Partial**: works with the limit the note gives.
- **Missing**: nothing in the app yet.

**Parity: 52 %** (18 done, 23 partial, 16 missing of 57). Partial counts half.

| Area | Parity | Done | Partial | Missing |
|---|---|---|---|---|
| [Sign-in and app](#sign-in-and-app) | 55 % | 3 | 6 | 2 |
| [Reading](#reading) | 61 % | 4 | 3 | 2 |
| [Filing](#filing) | 33 % | 2 | 2 | 5 |
| [Writing](#writing) | 46 % | 4 | 3 | 5 |
| [Search and navigation](#search-and-navigation) | 100 % | 4 | 0 | 0 |
| [Notifications](#notifications) | 40 % | 0 | 4 | 1 |
| [Calendar and people](#calendar-and-people) | 38 % | 0 | 3 | 1 |
| [Look and settings](#look-and-settings) | 67 % | 1 | 2 | 0 |

## Next

| # | Feature | Note |
|---|---|---|
| 1 | Start at login | In the tray, without a window |
| 2 | Real time | Listen, from inside the page, to the notification channel Outlook on the web opens for itself. `GetFolderChangeDigest` is the fallback: a light call that says what changed |

## Sign-in and app

| Feature | State | Note |
|---|---|---|
| Sign in as in a browser: SSO, MFA, conditional access | Done | Tokens never leave the page |
| Stay signed in from one start to the next | Partial | Not with WebView2 on Windows when the organization forbids it; `[engine] kind = "chromium"` avoids that |
| Start from the local cache, read offline | Done | What was synced |
| Changes made offline go out later | Done | Marks and moves. Writing a message needs the server |
| Ready-made files for the three OS | Partial | Not signed by Microsoft; signed by Apple once the project has a [certificate](packaging/macos/SIGNING.md). No Intel Mac, no Windows or Linux on ARM |
| Tray icon, close to tray | Partial | Not tried by hand yet. Linux needs a desktop that shows tray icons (GNOME: the AppIndicator extension); closing quits elsewhere |
| Single instance, second start brings the window to front | Partial | The hand-over is tested; the window coming to the front was not tried by hand yet |
| Start at login | Missing | |
| Updates from the app, stable or nightly | Partial | After a click. Not tried yet from one published version to the next |
| Several accounts | Partial | One window, one mailbox shown at a time. Not tried yet with two real accounts. No common inbox; the first one cannot be removed |
| Shared mailboxes | Missing | |

## Reading

| Feature | State | Note |
|---|---|---|
| Folders with unread counts | Done | |
| List by message or by conversation | Partial | A conversation only gathers the messages of the open folder |
| Messages as their sender made them | Partial | macOS and Windows. Native widgets on Linux: no colors or layout |
| Pictures from the web, safe by default | Done | Colleagues load by themselves, others on request, never in junk |
| Photos of people | Done | |
| Attachments: open | Done | Programs and scripts are only shown in their folder |
| Older mail than the first sync | Partial | Only through the server search |
| Focused and Other inbox | Missing | |
| Print | Missing | |

## Filing

| Feature | State | Note |
|---|---|---|
| Read, unread, flag | Done | |
| Archive, move, delete | Done | Deleting moves to Deleted Items, never for good |
| Act on a whole conversation | Partial | Its messages in the open folder |
| Undo the last action | Missing | |
| Categories | Missing | |
| Snooze, pin | Missing | |
| Report junk or phishing | Missing | Moving to the junk folder is possible |
| Create, rename, delete folders | Missing | |
| Rules, automatic replies | Partial | Automatic replies are shown, and rules have a link: both are changed in Outlook on the web |

## Writing

| Feature | State | Note |
|---|---|---|
| New message, bold, lists and links in Markdown | Done | |
| Drafts saved on the server while writing | Partial | A draft written in another client opens as plain text, without its files |
| Recipients completed from the cache and the directory | Done | |
| Send, after a confirmation | Done | |
| Attach files, drag and drop | Partial | 25 MB in all. They join the draft when it is sent |
| Reply and reply to all, in the same conversation | Done | |
| Forward with the files of the original | Partial | They cannot be taken out |
| Signature | Missing | |
| Pictures in the text | Missing | |
| Send later, undo send | Missing | |
| Importance, read receipts | Missing | |
| @mentions | Missing | |

## Search and navigation

| Feature | State | Note |
|---|---|---|
| Search the cache, with operators | Done | |
| Search the whole mailbox on the server | Done | Merged with the cache |
| Everything from the keyboard, keys can be changed | Done | |
| Command palette | Done | |

## Notifications

| Feature | State | Note |
|---|---|---|
| New mail shows up by itself | Partial | Checked every 30 seconds in front, every 5 minutes otherwise |
| Desktop notification, click opens the message | Partial | Mail of the inbox only. Tested in the window tests, not tried by hand on the three OS yet. On Linux a notification stays once its message is read |
| Reply, mark as read or archive from the notification | Missing | |
| Badge, sound | Partial | A number in the Dock of macOS, a dot on the tray icon elsewhere, no number on the taskbar of Windows. The sound is off by default. Not tried by hand yet |
| Quiet during Do not disturb | Partial | The OS holds the notifications back, and Rustlook has a switch of its own. The sound does not follow the OS |

## Calendar and people

| Feature | State | Note |
|---|---|---|
| See the calendar | Partial | Day, work week and week, every mailbox together, details of an event, next event in the status bar. Only read, and only the main calendar of each mailbox. No month view. Not tried on a real mailbox yet: `rustlook-dev read-check` does it |
| Answer an invitation | Partial | When, where, conflicts, link to join, answers with a message or another time, follow, cancellations. Allowed on a real mailbox, but the answers were not tried there yet: `rustlook-dev write-check --meetings` does it. |
| Meeting reminders | Missing | |
| Contacts, profile card | Partial | A click on the sender or a recipient shows what the directory knows of them. No list of contacts, and the manager is not told |

## Look and settings

| Feature | State | Note |
|---|---|---|
| Light and dark themes, follow the system | Done | |
| Settings window | Partial | Those of Rustlook and those of Outlook on the web. Many of the latter only act in Outlook on the web |
| Languages | Partial | English and French |

## Agents

Not counted in the parity: Outlook has no equivalent.

| Feature | State | Note |
|---|---|---|
| Local MCP server, off by default | Partial | Tested on the demo mailbox, not tried on a real one yet |
| Read and search the mail the user allows | Partial | Folder by folder. Same |
| Save drafts, send, move, delete | Partial | One permission each, off by default. Same |
| One-click setup for Claude Code, Codex CLI, Copilot CLI, VS Code and Cursor | Partial | Tested on made-up settings, not tried in each program yet |
| Have an agent of this computer write a reply | Partial | Claude Code and Codex. Not tried with a real answer yet |

## Out of scope

| Feature | Why |
|---|---|
| Deleting for good, emptying Deleted Items | A mistake could not be undone. Left to Outlook |
| Microsoft Graph with an app registration | Asks the organization for a consent that Rustlook exists to do without |
| Calls made from Rust with the tokens of the page | Tokens never leave the page (decision 1 in PLAN.md) |
| Copilot | Needs a Microsoft 365 Copilot license |
| Administration of the organization | Not mail |

## Adding a feature that changes the mailbox

1. Find how Outlook on the web does it: `rustlook-dev discover` records the shape of its calls,
   never a value.
2. Write the request, and a step of `rustlook-dev write-check` that tries it on messages the
   check creates itself, addressed to the owner of the mailbox only.
3. Keep it off in the app until that step has passed on a real mailbox with its owner's consent
   (`PROVEN` and `THREADED_REPLIES_PROVEN` in `crates/rustlook-core/src/owa_source.rs`).
4. Change the state in this file, and the counts at its top, in the same commit.

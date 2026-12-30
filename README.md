<p align="center"><img src="assets/logo/rustlook-256.png" width="128" alt="The Rustlook logo: a letter sealed with a rust-coloured seal that has an eye"></p>

<h1 align="center">Rustlook</h1>

<p align="center">
  A native, keyboard-first client for Outlook (Microsoft 365),<br>
  written in Rust with <a href="https://www.gpui.rs/">GPUI</a>, for Windows, Linux and macOS.
</p>

<p align="center">
  <a href="https://github.com/JohanDevl/rustlook/releases/latest"><img src="https://img.shields.io/github/v/release/JohanDevl/rustlook?label=release&amp;color=b7410e" alt="Latest release"></a>
  <a href="https://github.com/JohanDevl/rustlook/actions/workflows/ci.yml?query=branch%3Adevelop"><img src="https://img.shields.io/github/actions/workflow/status/JohanDevl/rustlook/ci.yml?branch=develop&amp;label=CI" alt="State of the CI on develop"></a>
  <a href="https://github.com/JohanDevl/rustlook/actions/workflows/audit.yml"><img src="https://img.shields.io/github/actions/workflow/status/JohanDevl/rustlook/audit.yml?branch=develop&amp;label=audit" alt="State of the RustSec audit of the dependencies"></a>
  <a href="#download"><img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-4c566a" alt="Platforms: Windows, Linux and macOS"></a>
  <a href="#build-from-source"><img src="https://img.shields.io/badge/Rust-1.100%2B-4c566a?logo=rust" alt="Rust 1.100 or newer"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-4c566a" alt="License: MIT or Apache 2.0"></a>
</p>

<p align="center">
  <a href="https://rustlook.johandev.com">Website</a> ·
  <a href="#download">Download</a> ·
  <a href="#using-it">Using it</a> ·
  <a href="#settings">Settings</a> ·
  <a href="#ai-agents">AI agents</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="ROADMAP.md">Roadmap</a> ·
  <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/dark.webp">
    <img src="assets/screenshots/read.webp" width="900" alt="The Rustlook window: folders on the left, the inbox in the middle, and an open message about a release plan on the right">
  </picture>
</p>

> [!WARNING]
> Rustlook is an unofficial project. It is not affiliated with, endorsed by or supported by
> Microsoft. It relies on internal APIs of Outlook on the web, which can change or stop working
> without notice. Check that using it is compatible with the policies of your organization
> before you sign in with a work account.

> [!NOTE]
> Early development. Rustlook reads, searches, files and writes mail on a Microsoft 365
> mailbox, on Windows, Linux and macOS; every kind of change it makes was tried on a real one
> first, except the answers to invitations, which were not tried there yet. The calendar is only
> read, and was tried on a real mailbox too. The automatic replies can only be looked at, until
> changing them was tried too.
> [ROADMAP.md](ROADMAP.md) says what works, what is missing and what comes next;
> [PLAN.md](PLAN.md) tracks the milestones, the decisions and the open problems.

## Highlights

- **No app for an admin to approve.** You sign in to Outlook on the web as usual, and tokens
  never leave that page ([how it works](#why)).
- **Keyboard first.** Everything is reachable from the keyboard, and `Ctrl+K` (`Cmd+K` on
  macOS) finds every command and folder.
- **A local cache.** Synced mail stays readable offline, and search answers from it at once.
- **Your calendar in a tab.** By day, work week or week, with every mailbox side by side and
  your next meeting in the status bar.
- **Remote pictures under control.** By default, only those of colleagues load by themselves.
- **Markdown for writing.** Drafts save themselves in your mailbox while you write.
- **AI agents, if you want them.** A local MCP server, off by default, with a permission for
  each kind of change.
- **Updates from the app.** Stable or nightly, and nothing is installed before you click.

## Screenshots

These show `rustlook --demo`, an invented mailbox.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/palette.webp" alt="The command palette open over the inbox, listing commands with their keys"><br>
      <b>Command palette</b><br>One shortcut leads to every command and every folder.
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/search.webp" alt="Search results in the message list, with the matching words highlighted"><br>
      <b>Search</b><br>Results come from the local cache, with the words found highlighted.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/write.webp" alt="A reply being written in Markdown in the pane on the right"><br>
      <b>Write</b><br>Messages are typed in Markdown and sent as HTML.
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/settings.webp" alt="The settings window on its Layout page, whose settings are shared with Outlook on the web"><br>
      <b>Settings</b><br>Those of Rustlook and those of your mailbox, in one window.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/read.webp" alt="The Rustlook window in its light theme"><br>
      <b>Light theme</b><br>Folders, messages and the open message, side by side.
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/dark.webp" alt="The same Rustlook window in its dark theme"><br>
      <b>Dark theme</b><br>It follows your system, or the theme you pick.
    </td>
  </tr>
</table>

## Why

In many organizations a third-party mail client that uses Microsoft Graph with its own app
registration stops at the "Need admin approval" screen. Rustlook asks nothing of the tenant:

1. It opens Outlook on the web in a Chromium engine it controls, with a profile of its own.
2. You sign in there as usual: SSO, MFA, conditional access, whatever your organization requires.
3. The page then stays hidden and serves as the backend. Rustlook runs its API calls inside the
   page over the Chrome DevTools Protocol and only gets JSON answers back.

Tokens, cookies and passwords never leave that page. Rustlook does not read, log or store them.

The approach comes from [rusty-teams](https://github.com/danieldaeschle/rusty-teams), which does
the same for Microsoft Teams.

## Download

Each [release](https://github.com/JohanDevl/rustlook/releases) has ready-made files:

| OS | File |
|---|---|
| macOS (Apple Silicon) | `rustlook-<version>-macos-arm64.dmg`: open it and drag Rustlook to Applications |
| Windows (x64) | `rustlook-<version>-windows-x64.exe`: a single program, nothing to install |
| Linux (x64) | `rustlook-<version>-linux-x86_64.AppImage` (make it executable, run it), or `rustlook_<version>_amd64.deb` |

The Windows files are not signed: SmartScreen may warn (More info, Run anyway). The notes of each
release say whether its macOS files are signed by Apple. If they are not, macOS refuses to open
Rustlook the first time: allow it in System Settings > Privacy & Security, **Open Anyway**.
`SHA256SUMS.txt` gives the checksum of each file. `rustlook-dev`, also in each release, runs
the read and write checks that try Rustlook on a new machine.

A release is made by raising the version of `Cargo.toml` (`[workspace.package]`, then
`cargo check` to update `Cargo.lock`) on `develop`, and merging `develop` into `release`. On
every push to `release`, `.github/workflows/release.yml` reads that version: if the tag
`v<version>` does not exist yet, it builds and packages for the three OS
(`scripts/package/`), creates the tag on that commit and publishes the release. A version
with a suffix (`0.3.0-rc.1`) gives a pre-release. A pull request to `release` that does not change
the version, or that takes one already released, cannot be merged.
[Signing the macOS packages](packaging/macos/SIGNING.md) says how to have them signed by Apple.

Every push to `develop` builds the same files as a **nightly**, to try what comes next before it
is released: a [pre-release](https://github.com/JohanDevl/rustlook/releases) named
`nightly-<date>-<time>` (UTC), with files such as `rustlook-nightly-20261226-1530-macos-arm64.dmg`.
A new push cancels the nightly still being built. A push that only changes documentation or the CI
gives no nightly.
A nightly uses the same settings and mail cache as the release. If it moved the cache to a newer
schema, the release refuses to open it afterwards: start the nightly with `RUSTLOOK_HOME` set to a
folder of its own to keep the two apart.

## Updates

Rustlook looks for a newer version when it starts, then every 6 hours, and tells you in the
window. Nothing is downloaded or installed before you click **Update**; a second click restarts
Rustlook on the new version. The command palette has the same command, *Look for an update, or
install the one found*.

| Installed as | What the click does |
|---|---|
| `Rustlook.app` (macOS) | Replaces the app where it is |
| `.exe` (Windows), AppImage (Linux) | Replaces the file where it is. It keeps its name, even one with an older version in it, so that shortcuts still work |
| `.deb` (Linux) | Installs the new package with `apt-get`; the system asks for your password (`pkexec`) |
| Anything else, or a folder you cannot write to | Opens the page of the release |

On macOS, move Rustlook to Applications first: it cannot replace itself inside the disk image.

Settings (`Cmd+,` or `Ctrl+,`) offers two channels, also in `config.toml`:

```toml
[updates]
channel = "stable"   # the releases; "nightly" for the pre-releases
check = true         # false: only look when asked
```

Rustlook never goes back to an older version, because a newer one may have changed the mail
cache. Going from nightly to stable therefore waits for the next release.

Versions up to 0.2.0 do not have this: download the next one by hand, once. A copy built from
source does not update itself.

## Requirements

| OS | Web engine |
|---|---|
| Windows 10/11 | [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (part of Windows 11), or a Chromium browser (see below) |
| Linux | A Chromium browser: Chrome, Edge, Chromium or Brave |
| macOS | A Chromium browser: Chrome, Edge, Chromium or Brave |

Many organizations do not let a sign-in persist ("Stay signed in?" is off). A Chromium
browser still keeps Rustlook's session from one start to the next. WebView2 does not: on
Windows you are then signed in again at each start, silently when Windows itself is signed
in to your organization, by hand otherwise. To avoid that, choose Edge or Chrome on Windows
too, in **Settings > Connection**, or in `config.toml`:

```toml
[engine]
kind = "chromium"
```

That page lists the browsers installed on the computer. Another one based on Chromium can be
chosen by its file. The choice applies the next time Rustlook starts.

## Using it

```bash
rustlook           # your mailbox
rustlook --demo    # an invented mailbox in memory: no account, no network
```

On the first start Rustlook says that it needs a session. Press Enter: a browser window opens
on the Microsoft sign-in page. Sign in as you always do; the window closes once Outlook on
the web has loaded, and Rustlook fills its cache. From then on the browser runs without any
window or Dock icon (Chromium headless; on Windows, WebView2 in a hidden window). The session stays in Rustlook's own
browser profile, so the next start goes straight to your mail. If the session expires, the
status bar offers to sign in again and the cache stays readable in the meantime.

**Several mailboxes.** "Add a mailbox", in the folder pane or in the palette, opens a sign-in for
another Microsoft 365 work account. The window shows one mailbox at a time: pick it in the folder
pane, or go to the next one with `g m`. The others keep in step in the background, and each is
found again as you left it. A message leaves from the mailbox it was written in, and the
confirmation names it. "Remove this mailbox" deletes the copy and the session of an added mailbox
from this computer; nothing changes on the server. The settings of Rustlook are the same for all.

Everything is reachable from the keyboard. `Ctrl` is `Cmd` on macOS.

| Keys | Action |
|---|---|
| `j` / `k`, arrows | Next / previous message |
| `Enter` | Open the message, then move to the reading pane |
| `Shift+G` | One line per conversation, or one per message |
| `[` / `]` | Next / previous message of the conversation of the open message |
| `Space` / `Shift+Space` | Scroll the message |
| `/` | Search: words, `from:`, `to:`, `subject:`, `has:attachment`, `is:unread`, `is:flagged`, `before:`, `after:`. The cache answers at once; `Enter` also asks the server |
| `g i`, `g s`, `g d` | Go to Inbox, Sent Items, Drafts |
| `g c` | Go to the calendar; `g i` goes back to the mail |
| `g m` | Show the next mailbox, when there are several |
| `Ctrl+K` | Command palette: every command and every folder |
| `Ctrl+1` / `2` / `3` | Focus the folders, the list, the reading pane |
| `i` / `Shift+I` | Show the remote pictures of the open message / always for this sender (by default only colleagues' load by themselves; see Settings) |
| `Cmd+,` / `Ctrl+,` | Settings: those of Rustlook and those of Outlook |
| `p` | Open an attachment with the app your OS has for it; programs and scripts are only shown in their folder |
| `o` | Open Outlook on the web in your browser |
| `Ctrl+R` | Check for new mail now |
| `e`, `#`, `u`, `s`, `v` | Archive, delete (to Deleted Items), read/unread, flag, move to a folder |
| `c`, `r`, `a`, `f` | New message, reply, reply all, forward |
| `y`, `t`, `n` | Accept, tentatively accept or decline the open invitation: opens the answer, which `Ctrl+Enter` sends |
| `w` | Have an agent installed on this computer write a reply (see [AI agents](#ai-agents)) |
| `Ctrl+Q` | Quit |

In the calendar:

| Keys | Action |
|---|---|
| Left / Right arrows | Previous / next days |
| `t` | Today |
| `d`, `x`, `w` | Day, work week, week |
| Up / Down arrows, `Space` | Scroll the hours |
| `j` / `k` | Open the next / previous event |
| `Esc` | Close the open event |

While writing a message:

| Keys | Action |
|---|---|
| `Tab` / `Shift+Tab` | Next / previous field; in a recipient field `Tab` takes the person offered |
| `Ctrl+Enter` | Send, after a confirmation |
| `Ctrl+Shift+A` | Attach files (they can also be dropped on the pane) |
| `Ctrl+Shift+Backspace` | Remove the last attachment |
| `Esc` | Close; what was written stays in Drafts |
| `Ctrl+Shift+D` | Discard the draft |

The text of a message is typed in Markdown (`**bold**`, `*italic*`, `- list`,
`[link](https://…)`) and sent as HTML. The draft saves itself in the Drafts folder of the
mailbox while you write, and `Enter` on a draft opens it again. Nothing is sent before you
confirm, unless you allow AI agents to send.

An invitation shows when and where the meeting takes place, what else is in your calendar at
that time, and a button to join it online. You can accept it, accept it tentatively, decline
it or, where Outlook allows it, follow it without attending, add a message, propose another time, or change your calendar without telling the organizer.
A button only prepares the answer: it leaves once you send it. A cancellation offers to remove
the meeting from your calendar. These answers were not tried on a real mailbox yet: check the first
ones in Outlook on the web, which `o` opens.

**Calendar.** The Calendar tab, at the top of the folder pane, shows the main calendar of each
mailbox. With several mailboxes their events are shown together, each mailbox in a color of its
own, and a click on its name in the pane hides or shows it. A click on an event tells who
attends, what each one answered, where it is and what it is about, with a button to join it
online. The status bar tells the next event of the mailboxes shown. The work week and its hours
are those of the settings of your mailbox. The calendar is only read: invitations are answered
from the mail they came in, and events are created in Outlook. What was read stays readable
offline. Rustlook remembers the view and the hidden mailboxes:

```toml
[calendar]
view = "work_week"     # or "day", "week"
hidden_mailboxes = []  # the mailboxes left out, by number: 1 is the first one
```

Closing the window leaves Rustlook running: its icon in the menu bar (macOS) or in the
notification area (Windows, Linux) brings the window back, and so does starting Rustlook
again or, on macOS, clicking its Dock icon. `Ctrl+Q` and the menu of the icon quit. A message
being written is saved in Drafts before the window closes. Settings has a switch to quit
instead (`[general] close_to_tray = false` in `config.toml`). Where the desktop shows no such
icon, as GNOME without the AppIndicator extension, closing the window quits.

**New mail.** A notification of your system tells the sender, the subject and the first words of
each new message of the inbox, in every mailbox and with the window closed too. A click opens the
message. More than three at once make a single notification, and none shows while that inbox is in
front of you. The icon of Rustlook shows that messages are unread: their number in the Dock on
macOS, a dot in the menu bar or in the notification area. **Settings > New mail alerts** has a
switch for each, a sound, and "Do not disturb", which is in the command palette as well:

```toml
[notifications]
enabled = true          # a notification for new mail
do_not_disturb = false  # true: neither notification nor sound for now
sound = false           # also plays while your system is set to not disturb
badge = true            # unread messages on the icon
```

If your session ends while the window is closed, a notification tells you to sign in again. macOS
asks once whether Rustlook may show notifications, and shows none for a copy started with
`cargo run`.

## Settings

`Cmd+,` or `Ctrl+,` opens two sets of settings in one window. Its search finds a setting by its
name, its page or its description.

**Rustlook** has the settings of the app on this computer: appearance, language, reading, new mail
alerts, what Rustlook may change in the mailbox, AI agents, synchronization, browser, keys, updates. They are saved in
`config.toml` as you change them. `rustlook-dev paths` prints where that file, the cache and the
browser profile live.

**Outlook** has the settings of the mailbox, on the pages Outlook on the web has them. They are
read from the mailbox and saved there, so they are the same in both. Nothing changes before
**Save**, and automatic replies ask for a confirmation.

- Rustlook follows those that make sense in it: the look of the message list, when a message is
  marked as read, what opens after a message was moved or deleted, the Bcc field. The others say
  that they only act in Outlook on the web.
- What has an editor of its own there (rules, signatures, categories, conditional formatting,
  quick steps and the like) is listed with a button that opens it in your browser.
- The automatic replies are only shown for now, with a button to change them in Outlook: saving
  them was not tried on a real mailbox yet. `rustlook --demo` has them working.

Rustlook can be kept from changing the mailbox, entirely or in part:

```toml
[mailbox]
writes = []                    # only read: no mark, no move, no draft, nothing sent
# writes = ["marks", "moves"]  # read and file, but never write or send
# kinds: "marks", "moves", "drafts", "send", "attachments", "settings", "replies", "meetings"
```

Left out, the default, Rustlook does what a mail client does. Sending from the window always
asks first.

## AI agents

Rustlook works with the AI agents of your computer in two ways. The demo has neither.

**Agents reach the mailbox (MCP).** Rustlook can host a local
[MCP](https://modelcontextprotocol.io) server while it runs. It is off by default:
**Settings > AI agents** turns it on, chooses what agents may do, and sets up Claude Code,
Codex CLI, Copilot CLI, VS Code and Cursor in one click. For any other agent, the same page
copies the configuration.

With several mailboxes, you choose which ones agents reach: all of them, later ones included, or
those you pick. Only the first one is picked at the start, so a mailbox you add stays closed to
agents until you open it. The permissions below hold for every mailbox they reach.

An agent can list folders and messages, search, read a message, a conversation or an
attachment, only in the folders you allow; none is allowed at first. Each change is a
permission of its own, off until you turn it on:

| Permission | What it lets agents do |
|---|---|
| Save drafts | Write new messages and replies in the Drafts folder. Rustlook tells you and offers to open them |
| Send mail | Send the drafts they saved, **without asking you**. Never a draft of yours, nor one you opened since |
| Move messages | Between the folders they may read |
| Delete messages | To Deleted Items, never for good |

```toml
[mcp]
enabled = false      # whether the server runs
port = 40725         # on 127.0.0.1
all_mailboxes = false  # true: every mailbox, later ones included
mailboxes = [1]      # otherwise those picked in Settings: 1 is the first one
all_folders = false  # true: every folder, later ones included
folders = []         # otherwise those picked in Settings, by their id on the server
drafts = false
send = false
moves = false
deletes = false
```

Rustlook tells you in its window when an agent saved a draft, sent, moved or deleted. A
permission taken away stops the agents already connected too, and none goes further than
`[mailbox] writes`. Read [SECURITY.md](SECURITY.md) before you let an agent send: a message it
reads can try to trick it.

**An agent writes a reply (`w`).** With Claude Code or Codex installed, Rustlook hands it the
text of the open message, the messages before it and what you want to say. The reply opens as a
draft, for you to change and send. The agent is started without your settings, your MCP servers,
a shell or the web ([SECURITY.md](SECURITY.md) has the details), and the server above need not
run. The text goes to the provider of the agent, with your own account there.

## Limits

- **Nothing is deleted for good.** Deleting moves a message to Deleted Items; emptying
  that folder is left to Outlook.
- **The files of a forwarded message cannot be taken out of the forward.** They go along, and
  show once the draft is saved.
- **On Linux, mail is drawn with native widgets.** Text, headings, lists, quotes, simple
  tables, links and pictures are shown; the colors, fonts and layouts of a newsletter are
  not (`o` opens Outlook on the web for those). On macOS and Windows a message is drawn by
  the web view of the OS, the way Outlook shows it; `[general] mail_view = "native"` in
  `config.toml` asks for the native drawing there too.
- **Messages are written in Markdown.** There is no rich-text editor, and a draft written in
  another client opens as plain text.
- **Files are added to the draft when it is sent**, not while it is written (up to 25 MB in
  all). A draft saved by Rustlook shows its files in Outlook only once it was sent.
- **The calendar is only read, and new.** It was tried on a real mailbox, not yet with two
  real accounts. It shows the main calendar of each mailbox, not the others nor those shared with you. There
  is no month view and no reminder, and AI agents do not see it.
- **No contacts, no shared mailboxes, no rules.**
- **Several mailboxes are new.** They were tested on invented mailboxes, not yet on two real
  accounts. Only Microsoft 365 work accounts are supported, there is no common inbox, and the first
  mailbox cannot be removed. Each mailbox runs a browser of its own, which takes memory.
- **Notifications have no buttons.** A click opens the message; replying or archiving is done in
  the window. They were not tried by hand on every system yet, and mail that a rule sorts into
  another folder than the inbox makes none.
- **No push.** New mail is checked for every 30 seconds while the window is in front, every
  5 minutes otherwise (`[sync]` in `config.toml`).
- **Windows keeps the session only where it can** (see Requirements).
- **Internal APIs.** Everything rests on what Outlook on the web does today. When Microsoft
  changes it, Rustlook breaks until it is updated.
- **No signature by Apple or Microsoft.** Windows and macOS warn before they run a file that was
  downloaded by hand.

## Build from source

Rust 1.100 or newer (MSRV). The toolchain is pinned in `rust-toolchain.toml`, so `rustup`
installs the right one by itself.

```bash
cargo run -p rustlook-ui                   # the app (binary `rustlook`)
cargo run -p rustlook-ui -- --demo         # the app on an invented mailbox
cargo run -p rustlook-dev -- engine-check  # checks the web engine, no account needed
cargo run -p rustlook-dev -- read-check    # reads your mailbox like the app, reports numbers
cargo run -p rustlook-dev -- settings-check  # reads its settings, reports names only
cargo run -p rustlook-dev -- --help        # the other developer tools
cargo test --workspace
```

Linux needs the GPUI build dependencies:

```bash
sudo apt install build-essential pkg-config libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev libxcb1-dev
```

## Workspace

| Crate | Job |
|---|---|
| `rustlook-ui` | GPUI desktop app, binary `rustlook` |
| `rustlook-core` | Models, sync engine, actions. No UI dependency |
| `rustlook-store` | SQLite cache, migrations, full-text search |
| `rustlook-bridge` | Web engine, DevTools protocol, Outlook on the web endpoints |
| `rustlook-mcp` | AI agents: the local MCP server, its setup in their settings, the replies they write |
| `rustlook-dev` | Developer tools |

Dependencies point one way: `ui -> mcp -> core -> (bridge, store)`.

## Contributing

`develop` is the default branch. Every pull request targets `develop`; `release` only receives
pull requests from `develop`, and releases are tagged on it. A merge into `release` needs CI
to pass on Linux, Windows and macOS.

An issue stays open until its fix is released. GitHub closes an issue as soon as `Fixes #12`
reaches `develop`, so write `Fixes-in-release: #12` in the commit message instead, on one line
for each issue: the issue moves to In review on `develop`, and the release workflow closes it
once the version is published.

## Security

See [SECURITY.md](SECURITY.md) for the threat model and how to report a vulnerability.

## Logo

The logo is in `assets/logo`: `rustlook.svg` is its source, with PNG sizes, `rustlook.icns`
(macOS) and `rustlook.ico` (Windows) made from it. It is Rustlook's own drawing and uses no
Microsoft mark.

## License

Parts of `rustlook-mcp` are adapted from rusty-teams, under the
[MIT license](crates/rustlook-mcp/LICENSE-rusty-teams).

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.

Outlook, Microsoft 365 and Microsoft Teams are trademarks of the Microsoft group of companies.
